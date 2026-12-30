// runtime/telemetry.c and a stand-in monitor on the virtual board of one part, in a loop shaped like the firmware's, with and without faults, and then in one shaped like an application.
//
//     probe_test PART PROGRAMS          a part of platform/host/parts and the directory of the recorded programs
//     probe_test PART --margin SEED     the clean windows with nothing tolerated
//     probe_test --parts                every part with the captures behind it, or - and what its file borrows
//
// the loop is in cycles, so its rates in kHz follow from the clock of the part.

#include "probe_monitor.h"
#include "qos/port.h"
#include "qos/telemetry.h"
#include "scenarios.h"
#include "vboard.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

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

static const vb_part_t *s_part;
static uint8_t s_stress;        // the first channel with a FIFO of 32 bytes, as the firmware's

static const vb_fault_kind_t s_probed_faults[] = { VB_FAULT_OBJECT_MOVED, VB_FAULT_CHANNEL_FAST, VB_FAULT_CHANNEL_SILENT, VB_FAULT_PROGRAM_LONG };
static const char *const s_fault_names[] = { "none", "object in another bank", "channel at twice its rate", "channel silent", "program a tenth longer" };
#define FAULTS (sizeof s_probed_faults / sizeof s_probed_faults[0])

// what the probe tolerates beyond a declaration: blocks too many, blocks too few and cycles longer, by placement and by rate from 50 to 800 kHz. these are the worst of 100,000 clean windows of probe_test stm32u585 --margin with the seeds 1001, 2002 and so on to 10010, rounded up. the clean windows below have other seeds.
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

static uint32_t address_in(uint8_t region, uint32_t offset) { return s_part->regions[region - 1u].base + offset; }

// the descriptors get the last region that holds nothing else, and share the data's on a part that has none left.
static uint32_t descriptors_apart_from(const uint8_t *taken, unsigned count, uint8_t data)
{
    for (uint8_t region = s_part->bank.banks; region > 0u; --region) {
        bool is_free = region != data;
        for (unsigned i = 0u; i < count; ++i) { is_free = is_free && taken[i] != region; }
        if (is_free) { return address_in(region, 0x3000u); }
    }
    return address_in(data, 0x3000u);
}

static uint32_t khz(uint32_t period_cyc) { return s_part->clock_hz / period_cyc / 1000u; }

static uint32_t period_of(uint32_t point)
{
    bank_channel_t asked;
    (void)laxity_sim_sweep_point(BANDWIDTH_SWEEP, point, &asked);
    return asked.period_cyc;
}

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
        s_part, seed, { [BANK_STACK] = address_in(where->stack, 0u), [BANK_BUFFER] = address_in(where->buffer, 0x1000u) }, LAXITY_SIM_TICK_PERIOD_CYC, LAXITY_SIM_TICK_COST_CYC,
    };
    check("the board opens", vb_open(&config), true);
    check("the monitor hears of every block", vb_on_block(s_stress, probe_on_block, HANDLER_CYC), true);
    qos_telemetry_init(s_part->clock_hz, s_part->clock_hz, 1u << 2);
    *loop = (loop_t){ .where = where, .opened = qos_cyc_now() };
}

// what a contract would say of this placement at this point: the quiet window, the audit's high end for the transactions a quiet window holds, one block more than fits it for the handler, and every periodic interrupt that can fall into it.
static uint32_t declared_cyc(const placement_t *where, const bank_channel_t *channel)
{
    const uint32_t blocks = QUIET_CYC / channel->period_cyc + 1u;
    const uint64_t xacts = (uint64_t)channel->xacts_per_block * QUIET_CYC / channel->period_cyc;
    const uint32_t cost = (where->buffer == where->data ? BUFFER_MILLICYC : 0u) + (where->stack == where->data ? STACK_MILLICYC : 0u);
    return QUIET_CYC + (uint32_t)(xacts * cost / 1000u) + blocks * HANDLER_CYC + LAXITY_SIM_TICK_COST_CYC;
}

// one pass of the loop: set the channel when the point changes, run the window, push its record, sleep, and drain while the CPU has nothing else to do. returns what the monitor reports.
static unsigned pass(loop_t *loop, uint32_t point, const probe_declaration_t *tolerated)
{
    static uint8_t out[2048];
    bank_channel_t asked;
    const placement_t *where = loop->where;

    (void)laxity_sim_sweep_point(BANDWIDTH_SWEEP, point, &asked);
    if (point != loop->point) {
        const uint32_t base = address_in(where->data, 0x8000u);
        const uint32_t descriptors = descriptors_apart_from((const uint8_t[]){ where->stack, where->buffer }, 2u, where->data);
        check("the channel starts", vb_channel_set(s_stress, &(vb_channel_t){ base, base + 256u, descriptors, 256u, 0u, asked.period_cyc, 4u, 8u }), true);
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
    check("a window runs", vb_run(&(bank_program_t){ bank_read_loop, BANK_READ_LOOP_LENGTH, ITERATIONS, 2u }), true);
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
            printf("  %-11s  %4u kHz %7u %17u %5u %7u %21d %6d %14d\n", s_placements[p].name, khz(period_of(k + 1u)), c->windows, c->flagged_object,
                   c->flagged_rate, c->flagged_length, c->above, c->below, c->longer);
        }
    }
}

// start one fault at the fifth window, and return whether the probe reported it in that window or the next.
static bool is_reported(uint32_t placement, uint32_t point, vb_fault_kind_t kind, uint32_t seed)
{
    const uint32_t fault_from = 5u;
    const uint8_t target = kind == VB_FAULT_CHANNEL_FAST || kind == VB_FAULT_CHANNEL_SILENT ? s_stress : 0u;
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
    printf("SIMULATED link down on %s: the ring refused %u records and the next header says %u\n", s_part->id, loop.refused, loop.dropped_on_wire);
}

static bank_program_t recorded(const char *directory, const char *name, uint64_t *quiet_cyc)
{
    char path[512];
    const char *problem = NULL;
    bank_recording_t out = {0};

    (void)snprintf(path, sizeof path, "%s/%s.txt", directory, name);
    if (!bank_recording_load(path, &out, &problem)) {
        fprintf(stderr, "FAIL %s: %s\n", path, problem);
        exit(1);
    }
    *quiet_cyc = out.quiet_cyc;
    return out.program;
}

// three objects, a recorded program as the work, a peripheral that writes into SRAM one word per request, an export channel that moves bytes from SRAM into a peripheral, and the record of every window in the production ring, whose push is charged to the CPU as a recorded program too. the rates stand for no particular peripheral.
enum { APP_STACK, APP_BUFFER, APP_RING, APP_INPUT_CYC = 64, APP_INPUT_BYTES = 256, APP_EXPORT_CYC = 128, APP_PASSES = 400, APP_MOVED_FROM = 390 };

static int by_size(const void *a, const void *b)
{
    const uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;
    return (x > y) - (x < y);
}

static void an_application(const char *programs)
{
    static uint8_t out[2048];
    static uint64_t push_cyc[APP_PASSES];
    const uint8_t input_channel = s_stress, export_channel = 0u;
    // the ring is in the bank the input and the export move through. the record is in the working buffer, which is object 1 of both programs.
    const uint8_t region[PROBE_OBJECTS] = { [APP_STACK] = 2u, [APP_BUFFER] = 1u, [APP_RING] = 3u };
    uint64_t work_alone, push_alone;
    const bank_program_t work = recorded(programs, "read_loop_1024x8", &work_alone), push = recorded(programs, "telemetry_push", &push_alone);
    const vb_config_t config = {
        s_part, 1u, { address_in(2u, 0u), address_in(1u, 0x1000u), address_in(3u, 0u) }, LAXITY_SIM_TICK_PERIOD_CYC, LAXITY_SIM_TICK_COST_CYC,
    };
    const uint32_t input = address_in(3u, 0x8000u), descriptors = descriptors_apart_from(region, PROBE_OBJECTS, 3u);
    const uint32_t block_cyc = APP_INPUT_CYC * APP_INPUT_BYTES / 4u;
    const probe_declaration_t declared = {
        .object_region = { region[0], region[1], region[2] }, .period_cyc = block_cyc, .blocks_above = 1u, .blocks_below = 1u,
        // neither channel touches the bank of an object the work uses, so the window is the work and the interrupts that can fall into it.
        .longest_cyc = (uint32_t)work_alone + ((uint32_t)work_alone / block_cyc + 1u) * HANDLER_CYC + LAXITY_SIM_TICK_COST_CYC, .longer_cyc = 50u,
    };
    uint32_t false_reports = 0u, late = 0u, bytes = 0u, refused = 0u;
    uint64_t lost = 0u, moved = 0u;

    s_random = 1u;
    check("the application's board opens", vb_open(&config), true);
    qos_telemetry_init(s_part->clock_hz, s_part->clock_hz, 1u << 2);
    check("a push runs", vb_run(&push), true);
    check("a push alone takes what was recorded", vb_truth()->length_cyc - vb_truth()->interrupt_cyc, push_alone);
    check("the input's interrupt", vb_on_block(input_channel, probe_on_block, HANDLER_CYC), true);
    check("the input starts", vb_channel_set(input_channel, &(vb_channel_t){ 0x40000000u, input, descriptors, APP_INPUT_BYTES, 4u, APP_INPUT_CYC, 4u, 8u }), true);
    check("the export starts", vb_channel_set(export_channel, &(vb_channel_t){ input + 0x1000u, 0x40000100u, descriptors + 64u, 512u, 1u, APP_EXPORT_CYC, 1u, 6u }), true);
    // two windows for each pass, and the one before the first pass.
    check("the ring's fault is taken", vb_fault_set(VB_FAULT_OBJECT_MOVED, APP_RING, 2u * APP_MOVED_FROM + 2u), true);
    probe_declare(&declared);
    for (uint32_t i = 0u; i < APP_PASSES; ++i) {
        const uint32_t start = qos_cyc_now();
        probe_begin();
        check("the work runs", vb_run(&work), true);
        const uint32_t end = qos_cyc_now();
        const unsigned failed = probe_end((const uint32_t[PROBE_OBJECTS]){ vb_object_address(0u), vb_object_address(1u), vb_object_address(2u) });
        if (i < APP_MOVED_FROM) { false_reports += failed != 0u; } else { late += failed != PROBE_OBJECT; }
        lost += vb_truth()->lost[input_channel] + vb_truth()->lost[export_channel];
        moved += vb_truth()->xacts[input_channel];

        const qos_infer_record_t record = { .release_cyc = start, .exec_cyc = qos_cyc_delta(start, end), .region_id = region[APP_BUFFER] };
        refused += !qos_telemetry_push(&record);
        check("the push runs", vb_run(&push), true);
        push_cyc[i] = vb_truth()->length_cyc - vb_truth()->interrupt_cyc;
        vb_sleep(100000u + below(10000u));
        bytes += (uint32_t)qos_telemetry_drain(out, sizeof out);
    }
    check("clean windows of the application that are flagged", false_reports, 0u);
    check("windows with the ring in another bank that are not flagged as that", late, 0u);
    check("requests the application's channels lost", lost, 0u);
    check("the input moves words", moved > 0u, true);
    check("records the application's ring refused", refused, 0u);
    check("the application's records leave the ring", bytes > APP_PASSES * QOS_RECORD_SIZE, true);
    // the ring is somewhere else in the last passes.
    qsort(push_cyc, APP_MOVED_FROM, sizeof push_cyc[0], by_size);
    check("no push beside traffic is shorter than one alone", push_cyc[0] >= push_alone, true);
    printf("SIMULATED one push into the ring on %s: %llu cycles on a quiet bank, and beside a word written every %d cycles and a byte read every %d %llu at the median and %llu at worst of %d\n",
           s_part->id, (unsigned long long)push_alone, APP_INPUT_CYC, APP_EXPORT_CYC, (unsigned long long)push_cyc[APP_MOVED_FROM / 2],
           (unsigned long long)push_cyc[APP_MOVED_FROM - 1], APP_MOVED_FROM);
    free((void *)work.instr);
    free((void *)push.instr);
}

static void print_parts(void)
{
    for (uint32_t i = 0u; i < vb_part_count; ++i) {
        printf("%s\t%s\t%s\n", vb_parts[i]->id, vb_parts[i]->captures == NULL ? "-" : vb_parts[i]->captures, vb_parts[i]->borrowed == NULL ? "-" : vb_parts[i]->borrowed);
    }
}

int main(int argc, char **argv)
{
    enum { WINDOWS_EACH = 2500, SEEDS = 5 };
    static clean_t clean[PLACEMENTS][POINTS];
    uint32_t windows = 0u, flagged = 0u, missed = 0u, runs = 0u;

    if (argc == 2 && strcmp(argv[1], "--parts") == 0) {
        print_parts();
        return 0;
    }
    s_part = argc >= 3 ? vb_part_named(argv[1]) : NULL;
    const bool is_margin = argc == 4 && strcmp(argv[2], "--margin") == 0 && atoi(argv[3]) > 0;
    if (s_part == NULL || (argc != 3 && !is_margin)) {
        fprintf(stderr, "usage: probe_test PART PROGRAMS | PART --margin SEED | --parts\n");
        return 2;
    }
    while (s_stress < BANK_PER_CONTROLLER - 1u && s_part->bank.controller[0].fifo_bytes[s_stress] != 32u) { s_stress++; }
    check("the part has a channel with a FIFO of 32 bytes", s_part->bank.controller[0].fifo_bytes[s_stress], 32u);
    if (is_margin) {
        puts("SIMULATED clean windows with nothing tolerated");
        run_clean((uint32_t)atoi(argv[3]), WINDOWS_EACH, NULL, clean);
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
                                khz(period_of(point)), seed, reported ? "reported, and listed as a known miss" : "not reported within two windows");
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
    an_application(argv[2]);
    printf("probe on %s: missed %u of %u faults, false reports %u in %u clean windows\n", s_part->id, missed, runs, flagged, windows);
    check("no clean window is flagged", flagged, 0u);
    if (s_failures == 0) { puts("probe tests ok"); }
    return s_failures == 0 ? 0 : 1;
}
