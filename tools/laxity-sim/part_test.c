// checks that hold for any part, whether anything was recorded on it or not, on random programs, placements and channels.
#include "part.h"

#include <stdio.h>
#include <string.h>

#define CASES         6000u
#define LONGEST       200u
#define MOST_CHANNELS 4u

static int s_failures;
static uint32_t s_random = 1u;

static void check(const char *part, const char *what, uint64_t got, uint64_t want)
{
    if (got != want) {
        fprintf(stderr, "FAIL %s, %s: got %llu, expected %llu\n", part, what, (unsigned long long)got, (unsigned long long)want);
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

typedef struct {
    bank_instr_t instr[LONGEST];
    bank_program_t program;
    uint8_t region[BANK_OBJECTS];
    uint32_t channels;
    struct { unsigned id; bank_channel_t config; uint64_t first; } channel[MOST_CHANNELS];
} case_t;

// everything random but the banks, which are drawn from the first banks of a part.
static void draw(case_t *c, const bank_part_t *part, uint8_t banks)
{
    c->program = (bank_program_t){ c->instr, 1u + below(LONGEST), 1u + below(20u), BANK_OBJECTS };
    for (uint32_t i = 0u; i < c->program.length; ++i) {
        const bank_kind_t kind = below(3u) == 0u ? BANK_ALU : (bank_kind_t)below(4u);
        c->instr[i] = (bank_instr_t){ kind, (uint8_t)below(BANK_OBJECTS), i > 0u && c->instr[i - 1u].kind == BANK_LOAD && below(2u) != 0u };
    }
    for (unsigned i = 0u; i < BANK_OBJECTS; ++i) { c->region[i] = (uint8_t)(1u + below(banks)); }
    c->channels = 1u + below(MOST_CHANNELS);
    for (uint32_t i = 0u; i < c->channels; ++i) {
        const unsigned controller = below(part->controllers);
        c->channel[i].id = controller * BANK_PER_CONTROLLER + below(part->controller[controller].channels);
        c->channel[i].first = below(300u);
        // half of the channels move a request of up to four transactions per trigger, and a third of the sides are a peripheral.
        const uint32_t request = below(2u) == 0u ? 0u : 1u + below(4u);
        c->channel[i].config = (bank_channel_t){
            .xacts_per_block = (request == 0u ? 1u : request) * (1u + below(below(2u) == 0u ? 4u : 100u)), .xacts_per_request = request, .period_cyc = below(6u) == 0u ? 0u : 1u + below(1000u),
            .width = (uint8_t)(1u << below(3u)), .descriptor_words = (uint8_t)(1u + below(8u)),
            .source = below(3u) == 0u ? BANK_PERIPHERAL : (uint8_t)(1u + below(banks)),
            .destination = below(3u) == 0u ? BANK_PERIPHERAL : (uint8_t)(1u + below(banks)), .descriptors = (uint8_t)(1u + below(banks)),
        };
    }
}

static bank_window_t run(bank_machine_t *m, const bank_part_t *part, const case_t *c, bool has_traffic)
{
    bank_window_t window = {0};

    bank_open(m, part, BANK_RULES);
    for (uint32_t i = 0u; i < c->channels && has_traffic; ++i) {
        check("any", "a legal channel is taken", bank_channel_set(m, c->channel[i].id, &c->channel[i].config, c->channel[i].first), true);
    }
    check("any", "a legal window is run", bank_window(m, &c->program, c->region, NULL, BANK_NEVER, &window), true);
    return window;
}

static bool is_used(const case_t *c, uint8_t bank)
{
    for (uint32_t i = 0u; i < c->program.length; ++i) {
        const bank_instr_t *instr = &c->instr[i];
        if ((instr->kind == BANK_LOAD || instr->kind == BANK_STORE) && c->region[instr->object] == bank) { return true; }
    }
    return false;
}

// the accesses the DMA made to the banks the program uses.
static uint64_t accesses_beside(const bank_machine_t *m, const case_t *c)
{
    uint64_t sum = 0u;

    for (unsigned id = 0u; id < BANK_CHANNELS; ++id) {
        const bank_channel_state_t *s = &m->channel[id];
        if (s->config.xacts_per_block == 0u) { continue; }
        const bool is_fetching = (m->channels_busy & (1u << id)) != 0u && s->to_write == 0u;
        sum += is_used(c, s->config.source) ? s->xacts + s->fifo_used : 0u;
        sum += is_used(c, s->config.destination) ? s->xacts : 0u;
        sum += is_used(c, s->config.descriptors) ? s->blocks * s->config.descriptor_words - (is_fetching ? s->to_fetch : 0u) : 0u;
    }
    return sum;
}

static bool is_same(const bank_window_t *a, const bank_window_t *b) { return a->window_cyc == b->window_cyc && a->interrupt_cyc == b->interrupt_cyc; }

static void turn_round(uint8_t *bank, uint8_t places, uint8_t banks)
{
    if (*bank != BANK_PERIPHERAL) { *bank = (uint8_t)((*bank - 1u + places) % banks + 1u); }
}

static void any_part(const vb_part_t *part)
{
    static bank_machine_t busy, other;
    static case_t c, renamed;
    uint32_t renamed_differ = 0u, shorter = 0u, not_free = 0u, not_once = 0u, over_bound = 0u;
    double worst = 0.0;

    for (uint32_t i = 0u; i < part->bank.banks; ++i) {
        check(part->id, "a region is numbered like its bank", part->regions[i].id, i + 1u);
    }
    for (uint32_t n = 0u; n < CASES; ++n) {
        draw(&c, &part->bank, part->bank.banks);
        const bank_window_t quiet = run(&other, &part->bank, &c, false), window = run(&busy, &part->bank, &c, true);

        const uint64_t accesses = accesses_beside(&busy, &c);
        shorter += window.window_cyc < quiet.window_cyc;
        const uint64_t lost = window.window_cyc - quiet.window_cyc;
        not_free += accesses == 0u && lost != 0u;
        over_bound += lost > 2u * accesses;
        if (accesses > 0u && (double)lost / (double)accesses > worst) { worst = (double)lost / (double)accesses; }
        for (uint32_t i = 0u; i < c.channels; ++i) {
            const bank_channel_state_t *s = &busy.channel[c.channel[i].id];
            const uint64_t read = s->xacts + s->fifo_used;
            const uint32_t per_block = s->config.xacts_per_block;
            // of a block that is under way, what is neither waiting for a trigger nor released has been read, and what need not be written any more has been written.
            const bool is_open = s->to_write > 0u;
            not_once += read != s->blocks * per_block + (is_open ? per_block - s->to_request - s->to_read : 0u) ||
                        s->xacts != s->blocks * per_block + (is_open ? per_block - s->to_write : 0u);
        }

        // turn the banks round by a random number of places, which gives every one another name.
        const uint8_t turn = (uint8_t)(1u + below(part->bank.banks - 1u));
        renamed = c;
        renamed.program.instr = renamed.instr;
        for (unsigned i = 0u; i < BANK_OBJECTS; ++i) { turn_round(&renamed.region[i], turn, part->bank.banks); }
        for (uint32_t i = 0u; i < c.channels; ++i) {
            turn_round(&renamed.channel[i].config.source, turn, part->bank.banks);
            turn_round(&renamed.channel[i].config.destination, turn, part->bank.banks);
            turn_round(&renamed.channel[i].config.descriptors, turn, part->bank.banks);
        }
        const bank_window_t again = run(&other, &part->bank, &renamed, true);
        renamed_differ += !is_same(&window, &again);
    }
    check(part->id, "windows that change with the names of the banks", renamed_differ, 0u);
    check(part->id, "windows that traffic makes shorter", shorter, 0u);
    check(part->id, "windows that traffic in other banks changes", not_free, 0u);
    check(part->id, "channels that did not write once what they read", not_once, 0u);
    check(part->id, "windows that lose more than two cycles per access of the DMA", over_bound, 0u);
    printf("SIMULATED %s: %u random cases hold the five general checks, and the CPU loses at most %.2f cycles per access of the DMA to its banks, where 2 is the bound\n",
           part->id, CASES, worst);
}

// a part with the same DMA and other addresses has to give the same windows in the banks both have.
static void the_sibling_equals_the_recorded_part(void)
{
    static bank_machine_t a, b;
    static case_t c;
    const vb_part_t *recorded = vb_part_named("stm32u585"), *sibling = vb_part_named("stm32u5a5");
    uint32_t differ = 0u;

    for (uint32_t n = 0u; n < CASES; ++n) {
        draw(&c, &recorded->bank, 3u);
        const bank_window_t one = run(&a, &recorded->bank, &c, true), two = run(&b, &sibling->bank, &c, true);
        differ += !is_same(&one, &two) || memcmp(one.cpu_wait_cyc, two.cpu_wait_cyc, sizeof one.cpu_wait_cyc) != 0;
    }
    check(sibling->id, "windows in SRAM1 to SRAM3 that differ from the STM32U585's", differ, 0u);
    printf("SIMULATED %s: %u random windows in SRAM1 to SRAM3 equal those of %s\n", sibling->id, CASES, recorded->id);
}

// what one transaction per request costs the read loop, worst over 151 periods from 12 to 10,000 cycles, in cycles per transaction that fell into the window. no capture has such a requester, so this is the model's word alone.
static void a_requester_that_is_not_a_copy(void)
{
    enum { OBJECTS = 2, PERIODS = 151, IN = 1, ELSEWHERE = 2, NODES = 3 };
    static const struct { const char *name; uint8_t source, destination; } rows[] = {
        { "peripheral to memory", BANK_PERIPHERAL, IN }, { "memory to peripheral", IN, BANK_PERIPHERAL }, { "memory to memory", IN, IN },
    };
    static bank_machine_t m;
    const vb_part_t *part = vb_part_named("stm32u585");
    const bank_program_t loop = { bank_read_loop, BANK_READ_LOOP_LENGTH, 1024u, OBJECTS };

    printf("SIMULATED cycles per transaction of the read loop on %s beside one transaction per request, worst of %d periods from 12 to 10000 cycles\n", part->id, PERIODS);
    printf("  %-22s %-20s %s\n", "requester", "stack in the bank", "buffer in the bank");
    for (unsigned r = 0u; r < sizeof rows / sizeof rows[0]; ++r) {
        double worst[OBJECTS] = {0};
        uint32_t at[OBJECTS] = {0};
        for (unsigned object = 0u; object < OBJECTS; ++object) {
            uint8_t region[OBJECTS] = { ELSEWHERE, ELSEWHERE };
            region[object] = IN;
            bank_window_t quiet, window;
            bank_open(&m, &part->bank, BANK_RULES);
            check(part->id, "a quiet window is run", bank_window(&m, &loop, region, NULL, BANK_NEVER, &quiet), true);
            double period = 12.0;
            for (int i = 0; i < PERIODS; ++i, period *= 1.04585) {
                const uint32_t cycles = i == PERIODS - 1 ? 10000u : (uint32_t)(period + 0.5);
                const bank_channel_t c = { 1024u, 1u, cycles, 2u, 8u, rows[r].source, rows[r].destination, NODES };
                bank_open(&m, &part->bank, BANK_RULES);
                check(part->id, "a legal channel is taken", bank_channel_set(&m, 0u, &c, 0u), true);
                check(part->id, "a window is run", bank_window(&m, &loop, region, NULL, BANK_NEVER, &window), true);
                const double cost = (double)(window.window_cyc - quiet.window_cyc) / (double)m.channel[0].xacts;
                if (cost > worst[object]) { worst[object] = cost; at[object] = cycles; }
            }
        }
        printf("  %-22s %.2f at %-5u cycles %.2f at %-5u cycles\n", rows[r].name, worst[BANK_STACK], at[BANK_STACK], worst[BANK_BUFFER], at[BANK_BUFFER]);
    }
}

int main(void)
{
    for (uint32_t i = 0u; i < vb_part_count; ++i) { any_part(vb_parts[i]); }
    the_sibling_equals_the_recorded_part();
    a_requester_that_is_not_a_copy();
    if (s_failures == 0) { puts("part tests ok"); }
    return s_failures == 0 ? 0 : 1;
}
