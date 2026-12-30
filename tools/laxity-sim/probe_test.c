// runtime/telemetry.c and a stand-in monitor on the virtual board, in a loop shaped like the firmware's, with and without faults.

#include "counters_dwt.h"
#include "probe_monitor.h"
#include "qos/telemetry.h"
#include "scenarios.h"
#include "vboard.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define STRESS       12u
#define ITERATIONS   1024u
#define QUIET_CYC    107520u
#define PASS_CYC     3200000u
#define PASS_LATE_CYC 215632u
#define HANDLER_CYC  30u
#define BANDWIDTH_SWEEP 0u
#define POINTS       5u
// thousandths of a cycle per transaction, the high ends the audit is given by tools/laxity-sim/closed_loop.py, which derives them from the model and fails when these are not the same.
#define BUFFER_MILLICYC 331u
#define STACK_MILLICYC  1163u

typedef struct {
    const char *name;
    uint8_t stack, buffer, data;
} placement_t;

static const placement_t s_placements[] = {
    { "nothing", 2u, 1u, 3u }, { "buffer", 2u, 1u, 1u }, { "stack", 2u, 1u, 2u }, { "both", 1u, 1u, 1u },
};
#define PLACEMENTS (sizeof s_placements / sizeof s_placements[0])

static const uint32_t s_base[] = { 0u, 0x20010000u, 0x20030000u, 0x20050000u };
static const vb_fault_kind_t s_probed_faults[] = { VB_FAULT_OBJECT_MOVED, VB_FAULT_CHANNEL_FAST, VB_FAULT_CHANNEL_SILENT, VB_FAULT_PROGRAM_LONG };
static const char *const s_fault_names[] = { "none", "object in another bank", "channel at twice its rate", "channel silent", "program a tenth longer" };
#define FAULTS (sizeof s_probed_faults / sizeof s_probed_faults[0])

// what the probe tolerates beyond a declaration: blocks too many, blocks too few and cycles longer, by placement and by rate from 50 to 800 kHz. these are the worst of 100,000 clean windows of probe_test --margin with the seeds 1001, 2002 and so on to 10010, rounded up. the clean windows below have other seeds.
#define TOLERATES(above, below, longer) { .blocks_above = (above), .blocks_below = (below), .longer_cyc = (longer) }
static const probe_declaration_t s_tolerated[PLACEMENTS][POINTS] = {
    { TOLERATES(1, 1, 50), TOLERATES(1, 1, 50), TOLERATES(1, 1, 200), TOLERATES(1, 1, 750), TOLERATES(1, 2, 3000) },
    { TOLERATES(1, 1, 50), TOLERATES(1, 1, 50), TOLERATES(1, 1, 200), TOLERATES(1, 1, 1300), TOLERATES(1, 2, 7600) },
    { TOLERATES(1, 1, 50), TOLERATES(1, 1, 50), TOLERATES(1, 1, 200), TOLERATES(1, 1, 4400), TOLERATES(1, 62, 10200) },
    { TOLERATES(1, 1, 50), TOLERATES(1, 1, 50), TOLERATES(1, 1, 50), TOLERATES(1, 1, 50), TOLERATES(1, 152, 50) },
};

// beside a stack in its own bank the channel cannot hold 800 kHz: it already loses triggers, so twice the rate moves the same blocks and there is nothing to see.
static bool is_known_miss(uint32_t placement, uint32_t point, vb_fault_kind_t kind)
{
    return kind == VB_FAULT_CHANNEL_FAST && point == POINTS && s_placements[placement].stack == s_placements[placement].data;
}

static uint32_t s_random = 1u;
static int s_failures;

typedef struct {
    const placement_t *where;
    uint32_t opened, pass;
    uint32_t point;             // 0 before the channel was first set
    uint32_t refused, bytes, dropped_on_wire;
} loop_t;

static void check(const char *what, uint64_t got, uint64_t want)
{
    if (got != want) {
        fprintf(stderr, "FAIL %s: got %llu, expected %llu\n", what, (unsigned long long)got, (unsigned long long)want);
        s_failures++;
    }
}

static uint32_t below(uint32_t limit)
{
    s_random ^= s_random << 13;
    s_random ^= s_random >> 17;
    s_random ^= s_random << 5;
    return s_random % limit;
}

static void open_loop(loop_t *loop, const placement_t *where, uint32_t seed)
{
    const vb_config_t config = {
        seed, { [BANK_STACK] = s_base[where->stack], [BANK_BUFFER] = s_base[where->buffer] + 0x1000u }, VB_TICK_PERIOD_CYC, VB_TICK_COST_CYC,
    };
    check("the board opens", vb_open(&config), true);
    check("the monitor hears of every block", vb_on_block(STRESS, probe_on_block, HANDLER_CYC), true);
    qos_telemetry_init(VB_CLOCK_HZ, VB_CLOCK_HZ, 1u << 2);
    *loop = (loop_t){ .where = where, .opened = qos_cyc_now() };
}

// what a contract would say of this placement at this point: the quiet window, the audit's high end for the transactions a quiet window holds, one block more than fits it for the handler, and every periodic interrupt that can fall into it.
static uint32_t declared_cyc(const placement_t *where, const bank_channel_t *channel)
{
    const uint32_t blocks = QUIET_CYC / channel->period_cyc + 1u;
    const uint64_t xacts = (uint64_t)channel->xacts_per_block * QUIET_CYC / channel->period_cyc;
    const uint32_t cost = (where->buffer == where->data ? BUFFER_MILLICYC : 0u) + (where->stack == where->data ? STACK_MILLICYC : 0u);
    return QUIET_CYC + (uint32_t)(xacts * cost / 1000u) + blocks * HANDLER_CYC + VB_TICK_COST_CYC;
}

// one pass of the loop: set the channel when the point changes, run the window, push its record, sleep, and drain while the CPU has nothing else to do. returns what the monitor reports.
static unsigned pass(loop_t *loop, uint32_t point, const probe_declaration_t *tolerated)
{
    static uint8_t out[2048];
    bank_channel_t asked;
    const placement_t *where = loop->where;

    (void)laxity_sim_sweep_point(BANDWIDTH_SWEEP, point, &asked);
    if (point != loop->point) {
        const uint32_t base = s_base[where->data] + 0x8000u;
        check("the channel starts", vb_channel_set(STRESS, &(vb_channel_t){ base, base + 256u, 0x28003000u, 256u, asked.period_cyc, 4u, 8u }), true);
        loop->point = point;
    }
    probe_declaration_t declaration = *tolerated;
    declaration.object_region[BANK_STACK] = where->stack;
    declaration.object_region[BANK_BUFFER] = where->buffer;
    declaration.period_cyc = asked.period_cyc;
    declaration.longest_cyc = declared_cyc(where, &asked);
    probe_declare(&declaration);

    const uint32_t start = qos_cyc_now();
    probe_begin();
    check("a window runs", vb_run(&(bank_program_t){ bank_read_loop, BANK_READ_LOOP_LENGTH, ITERATIONS }), true);
    const uint32_t end = qos_cyc_now();
    const uint32_t address[PROBE_OBJECTS] = { vb_object_address(BANK_STACK), vb_object_address(BANK_BUFFER) };
    const unsigned failed = probe_end(address);

    const qos_infer_record_t record = {
        .release_cyc = start, .exec_cyc = qos_cyc_delta(start, end), .region_id = where->buffer,
        .flags = qos_cyc_wrapped(start, end) ? QOS_FLAG_CYCCNT_WRAP : 0u, .aggressor_idx = (uint16_t)(point << 8 | where->data),
    };
    loop->refused += !qos_telemetry_push(&record);
    vb_sleep(qos_cyc_delta(qos_cyc_now(), loop->opened + ++loop->pass * PASS_CYC + below(PASS_LATE_CYC + 1u)));
    if (vb_link_ready()) {
        const size_t used = qos_telemetry_drain(out, sizeof out);
        loop->bytes += (uint32_t)used;
        // the drop counter of the header frame, behind the frame's eight bytes and three words.
        if (used > 0u) { loop->dropped_on_wire = out[20] | (uint32_t)out[21] << 8 | (uint32_t)out[22] << 16 | (uint32_t)out[23] << 24; }
    }
    return failed;
}

typedef struct {
    uint32_t windows, flagged_object, flagged_rate, flagged_length;
    int32_t above, below, longer;
} clean_t;

static void add(clean_t *clean, unsigned failed)
{
    const probe_distance_t d = probe_distance();
    clean->windows++;
    clean->flagged_object += (failed & PROBE_OBJECT) != 0u;
    clean->flagged_rate += (failed & PROBE_RATE) != 0u;
    clean->flagged_length += (failed & PROBE_LENGTH) != 0u;
    if (d.blocks_above > clean->above) { clean->above = d.blocks_above; }
    if (d.blocks_below > clean->below) { clean->below = d.blocks_below; }
    if (d.longer_cyc > clean->longer) { clean->longer = d.longer_cyc; }
}

// every placement in turn, with a random rate for every pass, so that the channel is set again all the time.
static void run_clean(uint32_t seed, uint32_t windows_each, const probe_declaration_t tolerated[PLACEMENTS][POINTS], clean_t clean[PLACEMENTS][POINTS])
{
    const probe_declaration_t nothing = {0};
    loop_t loop;

    s_random = seed;
    for (uint32_t p = 0u; p < PLACEMENTS; ++p) {
        for (uint32_t k = 0u; k < POINTS; ++k) { clean[p][k] = (clean_t){ .above = INT32_MIN, .below = INT32_MIN, .longer = INT32_MIN }; }
        open_loop(&loop, &s_placements[p], seed + p);
        for (uint32_t i = 0u; i < windows_each; ++i) {
            const uint32_t k = below(POINTS);
            add(&clean[p][k], pass(&loop, k + 1u, tolerated == NULL ? &nothing : &tolerated[p][k]));
            check("no fault is active", vb_truth()->fault, VB_FAULT_NONE);
        }
        check("a clean run drops no record", loop.refused + loop.dropped_on_wire, 0u);
        check("and its records leave the ring", loop.bytes > 0u, true);
    }
}

static void print_clean(clean_t clean[PLACEMENTS][POINTS])
{
    puts("  data shares  rate     windows   flagged: object  rate  length   worst: blocks above  below  cycles longer");
    for (uint32_t p = 0u; p < PLACEMENTS; ++p) {
        for (uint32_t k = 0u; k < POINTS; ++k) {
            const clean_t *c = &clean[p][k];
            printf("  %-11s  %3u kHz  %7u %17u %5u %7u %21d %6d %14d\n", s_placements[p].name, 50u << k, c->windows, c->flagged_object,
                   c->flagged_rate, c->flagged_length, c->above, c->below, c->longer);
        }
    }
}

// start one fault at the fifth window, and return whether the probe reported it in that window or the next.
static bool is_reported(uint32_t placement, uint32_t point, vb_fault_kind_t kind, uint32_t seed)
{
    const uint32_t fault_from = 5u;
    const uint8_t target = kind == VB_FAULT_CHANNEL_FAST || kind == VB_FAULT_CHANNEL_SILENT ? STRESS : 0u;
    unsigned failed = 0u;
    loop_t loop;

    s_random = seed;
    open_loop(&loop, &s_placements[placement], seed);
    check("the fault is taken", vb_fault_set(kind, target, fault_from), true);
    for (uint32_t i = 1u; i < fault_from + 2u; ++i) {
        const unsigned now = pass(&loop, point, &s_tolerated[placement][point - 1u]);
        check("the truth names the fault while it is active", vb_truth()->fault, i < fault_from ? VB_FAULT_NONE : kind);
        if (i < fault_from) { check("nothing is reported before the fault", now, 0u); } else { failed |= now; }
    }
    return failed != 0u;
}

// the ring is the production one, so the count of what it dropped has to come out of the next header.
static void a_dropped_record_reaches_the_wire(void)
{
    loop_t loop;

    open_loop(&loop, &s_placements[0], 7u);
    check("the fault is taken", vb_fault_set(VB_FAULT_LINK_DOWN, 0u, 3u), true);
    for (uint32_t i = 1u; i <= 40u; ++i) { (void)pass(&loop, 1u, &s_tolerated[0][0]); }
    check("the truth names the fault", vb_truth()->fault, VB_FAULT_LINK_DOWN);
    // 38 records and 32 places.
    check("the ring refuses what does not fit", loop.refused, 6u);
    check("nothing has said so yet", loop.dropped_on_wire, 0u);
    check("the link comes back", vb_fault_set(VB_FAULT_NONE, 0u, 41u), true);
    (void)pass(&loop, 1u, &s_tolerated[0][0]);
    // the record of this pass finds the ring still full.
    check("the header counts the dropped records", loop.dropped_on_wire, 7u);
    printf("SIMULATED link down: the ring refused %u records and the next header says %u\n", loop.refused, loop.dropped_on_wire);
}

int main(int argc, char **argv)
{
    enum { WINDOWS_EACH = 2500, SEEDS = 5 };
    static clean_t clean[PLACEMENTS][POINTS];
    uint32_t windows = 0u, flagged = 0u, missed = 0u, runs = 0u;

    if (argc != 1) {
        if (argc != 3 || strcmp(argv[1], "--margin") != 0 || atoi(argv[2]) <= 0) {
            fprintf(stderr, "usage: probe_test [--margin SEED]\n");
            return 2;
        }
        puts("SIMULATED clean windows with nothing tolerated");
        run_clean((uint32_t)atoi(argv[2]), WINDOWS_EACH, NULL, clean);
        print_clean(clean);
        return s_failures == 0 ? 0 : 1;
    }

    puts("SIMULATED clean windows, with a block interrupt and the periodic one running");
    run_clean(1u, WINDOWS_EACH, s_tolerated, clean);
    print_clean(clean);
    for (uint32_t p = 0u; p < PLACEMENTS; ++p) {
        for (uint32_t k = 0u; k < POINTS; ++k) {
            windows += clean[p][k].windows;
            // a window can fail more than one check, so this is an upper bound on the windows and 0 when they are.
            flagged += clean[p][k].flagged_object + clean[p][k].flagged_rate + clean[p][k].flagged_length;
        }
    }

    puts("SIMULATED faults, each from its fifth window on, in every placement at every rate");
    for (uint32_t f = 0u; f < FAULTS; ++f) {
        uint32_t of_fault = 0u, known = 0u;
        for (uint32_t p = 0u; p < PLACEMENTS; ++p) {
            for (uint32_t point = 1u; point <= POINTS; ++point) {
                for (uint32_t seed = 1u; seed <= SEEDS; ++seed) {
                    const bool reported = is_reported(p, point, s_probed_faults[f], seed);
                    const bool is_known = is_known_miss(p, point, s_probed_faults[f]);
                    of_fault += !reported;
                    known += !reported && is_known;
                    if (reported == is_known) {
                        fprintf(stderr, "FAIL %s, %s shared, %u kHz, seed %u: %s\n", s_fault_names[s_probed_faults[f]], s_placements[p].name,
                                25u << point, seed, reported ? "reported, and listed as a known miss" : "not reported within two windows");
                        s_failures++;
                    }
                }
            }
        }
        printf("  %-26s missed %u of %u, %u of them known\n", s_fault_names[s_probed_faults[f]], of_fault, (unsigned)(PLACEMENTS * POINTS * SEEDS), known);
        missed += of_fault;
        runs += PLACEMENTS * POINTS * SEEDS;
    }
    a_dropped_record_reaches_the_wire();
    printf("probe: missed %u of %u faults, false reports %u in %u clean windows\n", missed, runs, flagged, windows);
    check("no clean window is flagged", flagged, 0u);
    if (s_failures == 0) { puts("probe tests ok"); }
    return s_failures == 0 ? 0 : 1;
}
