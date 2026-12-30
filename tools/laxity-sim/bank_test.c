// small cases of bank.c whose answers are worked out by hand beside each assertion, and random ones where two ways of running the model have to agree.

#include "part.h"

#include <stdio.h>
#include <string.h>

#define LENGTH(program) ((uint32_t)(sizeof(program) / sizeof((program)[0])))
#define LDR { BANK_LOAD, BANK_STACK, false }
#define STR { BANK_STORE, BANK_STACK, false }
#define ALU { BANK_ALU, BANK_STACK, false }
#define USE { BANK_ALU, BANK_STACK, true }
#define BCC { BANK_BRANCH, BANK_STACK, false }

// a channel whose FIFO holds eight words, and one whose FIFO holds two.
#define LONG_FIFO  12u
#define SHORT_FIFO 0u
// xacts per block and per request, period, width, descriptor words, source, destination and descriptors.
#define UNGATED_IN_SRAM1 { 64u, 0u, 0u, 4u, 8u, 1u, 1u, 1u }

static const uint8_t s_sram1[BANK_OBJECTS] = { 1u, 1u };
static bank_machine_t s_machine;
static const bank_part_t *s_part;
static int s_failures;

static void check(const char *what, uint64_t got, uint64_t want)
{
    if (got != want) {
        fprintf(stderr, "FAIL %s: got %llu, expected %llu\n", what,
                (unsigned long long)got, (unsigned long long)want);
        s_failures++;
    }
}

// the victim in SRAM1 beside count channels that all start in cycle 0.
static bank_window_t run(const bank_instr_t *instr, uint32_t length, uint32_t iterations,
                         const bank_channel_t *channels, unsigned count, unsigned rules)
{
    const bank_program_t program = { instr, length, iterations, 2u };
    bank_window_t window = {0};

    bank_open(&s_machine, s_part, rules);
    for (unsigned i = 0u; i < count; ++i) {
        check("a legal channel is taken", bank_channel_set(&s_machine, LONG_FIFO + i, &channels[i], 0u), true);
    }
    check("a legal window is run", bank_window(&s_machine, &program, s_sram1, NULL, BANK_NEVER, &window), true);
    return window;
}

static uint64_t blocks(void)
{
    uint64_t sum = 0u;
    for (unsigned i = 0u; i < BANK_CHANNELS; ++i) { sum += s_machine.channel[i].blocks; }
    return sum;
}

// the cycles one block takes with the CPU asleep, from the first cycle to the one that writes the last word.
static uint64_t alone(unsigned id, bank_channel_t channel)
{
    bank_open(&s_machine, s_part, BANK_RULES);
    check("a legal channel is taken", bank_channel_set(&s_machine, id, &channel, 0u), true);
    while (s_machine.channel[id].blocks == 0u) { bank_sleep(&s_machine, s_machine.now + 1u, NULL, false); }
    return s_machine.now + 1u;
}

static void the_cpu_against_one_channel(void)
{
    const bank_channel_t ungated = UNGATED_IN_SRAM1;
    const bank_instr_t plain[] = { LDR, USE, STR, ALU, BCC };
    const bank_instr_t one_load[] = { LDR };
    const bank_instr_t two_loads[] = { LDR, LDR };
    const bank_instr_t store_load[] = { STR, LDR };
    const bank_instr_t store_alu_load[] = { STR, ALU, LDR };
    const bank_instr_t load_alu_load[] = { LDR, ALU, LDR };
    const bank_instr_t late_loads[] = { ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, LDR, LDR };
    bank_window_t w;

    // five instructions, one more for the use of the load and one more for the taken branch.
    check("uncontended", run(plain, LENGTH(plain), 1u, NULL, 0u, BANK_RULES).window_cyc, 7u);
    check("uncontended, ten times", run(plain, LENGTH(plain), 10u, NULL, 0u, BANK_RULES).window_cyc, 70u);

    // cycle 0 serves a read and issues the load. in cycle 1 the CPU follows port 0, so the bank idles, and nothing can be written before cycle 4. cycle 2 serves the CPU, and an instruction after the load issues there.
    w = run(one_load, 1u, 1u, &ungated, 1u, BANK_RULES);
    check("one load against a block", w.window_cyc, 2u);
    check("one load waited in cycle 1", w.cpu_wait_cyc[0], 1u);
    check("one load, no idle cycle", run(one_load, 1u, 1u, &ungated, 1u, BANK_KEEP_GRANT).window_cyc, 1u);

    // the second load issues in cycle 2, asks in cycle 3 right after the CPU was served, and keeps the bank.
    check("two adjacent loads", run(two_loads, 2u, 1u, &ungated, 1u, BANK_RULES).window_cyc, 3u);
    // without the kept grant cycle 3 serves port 0, cycle 4 the first write, cycle 5 idles and cycle 6 serves the second load.
    check("two adjacent loads, no kept grant", run(two_loads, 2u, 1u, &ungated, 1u, BANK_IDLE_CYCLE).window_cyc, 6u);

    // the store's beat is served in cycle 2 like the load's above. the load behind it cannot issue before that, asks in cycle 3 and keeps the bank.
    w = run(store_load, 2u, 1u, &ungated, 1u, BANK_RULES);
    check("a store and a load", w.window_cyc, 3u);
    check("a store and a load waited", w.cpu_wait_cyc[0], 1u);
    // the ALU instruction issues in cycle 1 while the store waits, so it costs nothing.
    check("a store does not hold an ALU instruction", run(store_alu_load, 3u, 1u, &ungated, 1u, BANK_RULES).window_cyc, 3u);
    // a load does hold it, to cycle 2. the second load issues in cycle 3 and asks in cycle 4, after port 0 was served in cycle 3. cycle 4 serves the first write, cycle 5 idles and cycle 6 serves the load.
    check("a load holds an ALU instruction", run(load_alu_load, 3u, 1u, &ungated, 1u, BANK_RULES).window_cyc, 6u);

    // a block of one word is read in cycle 0 and written in cycle 4, and its descriptor ends in cycle 12. the first load issues in cycle 13 and asks in cycle 14, where the bank still belongs to port 1 and idles once. it is served in cycle 15, and the second load asks in cycle 16 and pays nothing.
    const bank_channel_t one_word = { 1u, 0u, 1000u, 4u, 8u, 1u, 1u, 1u };
    check("a load long after a block", run(late_loads, LENGTH(late_loads), 1u, &one_word, 1u, BANK_RULES).window_cyc, 16u);
    check("a load long after a block, no idle cycle", run(late_loads, LENGTH(late_loads), 1u, &one_word, 1u, BANK_KEEP_GRANT).window_cyc, 15u);

    const bank_channel_t apart = { 64u, 0u, 0u, 4u, 8u, 2u, 2u, 2u };
    w = run(plain, LENGTH(plain), 10u, &apart, 1u, BANK_RULES);
    check("a block in another bank costs nothing", w.window_cyc, 70u);
    check("and the CPU never waits for it", w.cpu_wait_cyc[0] + w.cpu_wait_cyc[1], 0u);

    // 78 instructions, 26 uses of a load and one taken branch.
    check("1024 iterations of the read loop", run(bank_read_loop, BANK_READ_LOOP_LENGTH, 1024u, NULL, 0u, BANK_RULES).window_cyc, 107520u);
}

static void channels_and_triggers(void)
{
    const bank_instr_t alu[] = { ALU };

    // a block of four words reads in cycles 0 to 3, writes in 4 to 7 and fetches eight words in 8 to 15, so the channel is busy in cycles 0 to 15. the trigger at 10 is remembered and starts the second block at 16, which is busy to 31. the trigger at 20 is remembered for cycle 32 and the one at 30 is lost. last words are written in cycles 7, 23 and 39.
    (void)run(alu, 1u, 41u, &(bank_channel_t){ 4u, 0u, 10u, 4u, 8u, 2u, 2u, 2u }, 1u, BANK_RULES);
    check("blocks from remembered triggers", blocks(), 3u);
    check("triggers lost", s_machine.channel[LONG_FIFO].triggers_lost, 1u);
    // at a period of 20 no trigger finds the channel busy, and blocks end in cycles 7, 27 and 47.
    (void)run(alu, 1u, 41u, &(bank_channel_t){ 4u, 0u, 20u, 4u, 8u, 2u, 2u, 2u }, 1u, BANK_RULES);
    check("blocks at a period that fits", blocks(), 2u);
    check("no trigger lost at a period that fits", s_machine.channel[LONG_FIFO].triggers_lost, 0u);

    // two channels released together share both ports. port 0 reads A, B, A and B in cycles 0 to 3. from cycle 4 the ports take turns in the bank, port 1 first, so writes fall in cycles 4, 6, 8, 10, 12 and reads in 5, 7, 9, 11, and the last three writes follow in 13, 14 and 15. A ends in cycle 14 and B in cycle 15.
    const bank_channel_t two[] = { { 4u, 0u, 1000u, 4u, 8u, 2u, 2u, 2u }, { 4u, 0u, 1000u, 4u, 8u, 2u, 2u, 2u } };
    (void)run(alu, 1u, 13u, two, 2u, BANK_RULES);
    check("neither of two channels has ended in cycle 13", blocks(), 0u);
    (void)run(alu, 1u, 14u, two, 2u, BANK_RULES);
    check("the first of two channels ends in cycle 14", blocks(), 1u);
    (void)run(alu, 1u, 15u, two, 2u, BANK_RULES);
    check("the second of two channels ends in cycle 15", blocks(), 2u);

    // one bank serves one read and one write per transaction, which is 2.001 cycles per transaction on the board in SRAM2 and SRAM4. the four words read before the first write leave the last writes with nothing to wait for.
    check("the DMA alone in one bank", alone(LONG_FIFO, (bank_channel_t){ 1024u, 0u, 1000u, 4u, 8u, 1u, 1u, 1u }), 2048u);
    // across two banks a word is read every cycle and written four cycles later.
    check("the DMA alone across two banks", alone(LONG_FIFO, (bank_channel_t){ 64u, 0u, 1000u, 4u, 8u, 1u, 2u, 1u }), 68u);
    // with a FIFO of two words the pair read in cycles 0 and 1 is written in 4 and 6, with the next read in between, and every pair after it takes five cycles more. the fourth pair ends in cycle 21.
    check("a FIFO of two words", alone(SHORT_FIFO, (bank_channel_t){ 8u, 0u, 1000u, 4u, 6u, 1u, 1u, 1u }), 22u);

    // a channel that is armed and never triggered moves nothing.
    const bank_instr_t one_load[] = { LDR };
    const bank_channel_t armed = { 64u, 0u, BANK_ARMED, 4u, 8u, 1u, 1u, 1u };
    check("an armed channel", run(one_load, 1u, 10u, &armed, 1u, BANK_RULES).window_cyc, 10u);
    check("an armed channel completes no block", blocks(), 0u);
}

static void requests_and_peripherals(void)
{
    const bank_instr_t alu[] = { ALU };
    const bank_instr_t one_load[] = { LDR };

    // four words from a peripheral into SRAM2, one every 10 cycles: each is read in the cycle of its request and written four cycles later, so the block ends in cycle 34, and the descriptor is read in cycles 35 to 42.
    const bank_channel_t receives = { 4u, 1u, 10u, 4u, 8u, BANK_PERIPHERAL, 2u, 2u };
    (void)run(alu, 1u, 33u, &receives, 1u, BANK_RULES);
    check("three words of a block that is not over", s_machine.channel[LONG_FIFO].xacts * 10u + blocks(), 30u);
    (void)run(alu, 1u, 34u, &receives, 1u, BANK_RULES);
    check("the fourth word ends the block", s_machine.channel[LONG_FIFO].xacts * 10u + blocks(), 41u);
    // the request at 40 finds the descriptor being read and is remembered, so its word is read in cycle 43 and written in cycle 47.
    (void)run(alu, 1u, 46u, &receives, 1u, BANK_RULES);
    check("a request during the descriptor waits for it", s_machine.channel[LONG_FIFO].xacts, 4u);
    (void)run(alu, 1u, 47u, &receives, 1u, BANK_RULES);
    check("and is served after it", s_machine.channel[LONG_FIFO].xacts, 5u);
    check("and is not lost", s_machine.channel[LONG_FIFO].triggers_lost, 0u);

    // four words per request and a request every two cycles, with a word read per cycle. the requests at 2, 4 and 8 are remembered and the ones at 6 and 10 are lost.
    (void)run(alu, 1u, 11u, &(bank_channel_t){ 64u, 4u, 2u, 4u, 8u, BANK_PERIPHERAL, 2u, 2u }, 1u, BANK_RULES);
    check("requests that found one remembered", s_machine.channel[LONG_FIFO].triggers_lost, 2u);

    // the load waits for one idle cycle behind the write of cycle 4, and a channel that only reads another bank or a register costs it nothing.
    const bank_instr_t fifth[] = { ALU, ALU, ALU, ALU, LDR };
    const bank_channel_t writes = { 4u, 1u, 1000u, 4u, 8u, BANK_PERIPHERAL, 1u, 2u }, sends = { 4u, 1u, 1000u, 4u, 8u, 2u, BANK_PERIPHERAL, 2u };
    check("a load behind a word from a peripheral", run(fifth, LENGTH(fifth), 1u, &writes, 1u, BANK_RULES).window_cyc, 6u);
    check("a load beside a word from another bank to a peripheral", run(one_load, 1u, 10u, &sends, 1u, BANK_RULES).window_cyc, 10u);
}

// a load from flash or from a register of the core takes its cycle and holds up an instruction that uses it, and no traffic delays it.
static void accesses_that_reach_no_bank(void)
{
    const bank_instr_t literal[] = { { BANK_LOAD, BANK_NOWHERE, false }, { BANK_ALU, BANK_NOWHERE, true }, { BANK_LOAD, BANK_NOWHERE, false }, ALU, { BANK_STORE, BANK_NOWHERE, false } };
    const bank_channel_t busy = { 64u, 0u, 0u, 4u, 8u, 1u, 1u, 1u };

    check("a load from nowhere and an instruction that uses it", run(literal, 2u, 1u, NULL, 0u, BANK_RULES).window_cyc, 3u);
    check("a program that reaches no bank", run(literal, LENGTH(literal), 100u, NULL, 0u, BANK_RULES).window_cyc, 600u);
    check("the same beside traffic", run(literal, LENGTH(literal), 100u, &busy, 1u, BANK_RULES).window_cyc, 600u);
}

static void refusals(void)
{
    const bank_instr_t one_load[] = { LDR };
    const bank_program_t program = { one_load, 1u, 1u, 2u };
    bank_window_t untouched = { .window_cyc = 9u };
    const bank_channel_t bad[] = {
        { 0u, 0u, 1u, 4u, 8u, 1u, 1u, 1u }, { 1u, 0u, 1u, 0u, 8u, 1u, 1u, 1u }, { 1u, 0u, 1u, 3u, 8u, 1u, 1u, 1u },
        { 1u, 0u, 1u, 4u, 0u, 1u, 1u, 1u }, { 1u, 0u, 1u, 4u, 8u, 5u, 1u, 1u }, { 1u, 0u, 1u, 4u, 8u, 1u, 1u, 0u }, { 4u, 3u, 1u, 4u, 8u, 1u, 1u, 1u }, { 4u, 8u, 1u, 4u, 8u, 1u, 1u, 1u }, { 1u, 0u, 1u, 4u, 8u, 1u, 5u, 1u },
        { 1u, 0u, 1u, 4u, 8u, 1u, 1u, 5u },
    };

    bank_open(&s_machine, s_part, BANK_RULES);
    for (unsigned i = 0u; i < sizeof bad / sizeof bad[0]; ++i) {
        check("an illegal channel is refused", bank_channel_set(&s_machine, 0u, &bad[i], 0u), false);
    }
    check("a channel the model does not have is refused", bank_channel_set(&s_machine, 16u, NULL, 0u), false);
    check("a region that is not 1 to 4 is refused", bank_window(&s_machine, &program, (const uint8_t[]){ 1u, 5u }, NULL, BANK_NEVER, &untouched), false);
    check("a program of nothing is refused", bank_window(&s_machine, &(bank_program_t){ one_load, 0u, 1u, 2u }, s_sram1, NULL, BANK_NEVER, &untouched), false);
    check("a refusal leaves the result alone", untouched.window_cyc, 9u);
}

static uint32_t s_random = 1u;

static uint32_t below(uint32_t limit)
{
    s_random ^= s_random << 13;
    s_random ^= s_random >> 17;
    s_random ^= s_random << 5;
    return s_random % limit;
}

// what a handler saw, folded into one number so that the order and the clock of every call count.
typedef struct {
    bank_machine_t machine;
    bank_interrupts_t interrupts;
    uint32_t alarm_every, cost;
    uint64_t calls, seen;
} sleeper_t;

static uint32_t take(void *context)
{
    sleeper_t *s = context;
    const uint32_t ended = s->machine.channels_completed & s->interrupts.channels;
    s->calls++;
    s->seen = (s->seen ^ s->machine.now ^ ((uint64_t)ended << 40)) * 1099511628211u;
    s->machine.channels_completed &= ~ended;
    if (s->machine.now >= s->interrupts.alarm_cyc) { s->interrupts.alarm_cyc += s->alarm_every; }
    return s->cost;
}

// a sleep that skips what repeats has to end where stepping through the same sleep ends, after a window that leaves blocks in flight.
static void a_skipped_sleep_equals_a_stepped_one(uint32_t configurations)
{
    static sleeper_t stepped, skipped;
    uint32_t differ = 0u;

    for (uint32_t n = 0u; n < configurations; ++n) {
        const bank_program_t program = { bank_read_loop, BANK_READ_LOOP_LENGTH, 1u + below(20u), 2u };
        const uint8_t region[BANK_OBJECTS] = { (uint8_t)(1u + below(4u)), (uint8_t)(1u + below(4u)) };
        const uint32_t channels = below(4u);
        bank_window_t window;

        memset(&stepped, 0, sizeof stepped);
        bank_open(&stepped.machine, s_part, BANK_RULES);
        for (uint32_t i = 0u; i < channels; ++i) {
            const uint32_t request = 1u + below(4u);
            const bank_channel_t c = {
                request * (1u + below(100u)), below(2u) == 0u ? 0u : request, below(4u) == 0u ? 0u : 10u + below(400u) * 10u, (uint8_t)(1u << below(3u)), (uint8_t)(1u + below(8u)),
                (uint8_t)below(5u), (uint8_t)below(5u), (uint8_t)(1u + below(4u)),
            };
            check("a legal channel is taken", bank_channel_set(&stepped.machine, below(16u), &c, below(500u)), true);
        }
        check("a legal window is run", bank_window(&stepped.machine, &program, region, NULL, BANK_NEVER, &window), true);
        stepped.alarm_every = 100u + below(5000u);
        stepped.cost = below(90u);
        stepped.interrupts = (bank_interrupts_t){
            .channels = below(3u) == 0u ? 0u : below(1u << 16u),
            .alarm_cyc = below(2u) == 0u ? BANK_NEVER : stepped.machine.now + below(3000u), .take = take,
        };
        skipped = stepped;
        stepped.interrupts.context = &stepped;
        skipped.interrupts.context = &skipped;
        const uint64_t until = stepped.machine.now + below(100000u);
        const bool interrupted = below(4u) != 0u;
        bank_sleep(&stepped.machine, until, interrupted ? &stepped.interrupts : NULL, false);
        bank_sleep(&skipped.machine, until, interrupted ? &skipped.interrupts : NULL, true);

        bool same = stepped.machine.now == skipped.machine.now && stepped.calls == skipped.calls && stepped.seen == skipped.seen &&
                    stepped.machine.channels_completed == skipped.machine.channels_completed &&
                    stepped.interrupts.alarm_cyc == skipped.interrupts.alarm_cyc &&
                    bank_same_state(&stepped.machine, &skipped.machine);
        for (unsigned id = 0u; id < BANK_CHANNELS; ++id) {
            const bank_channel_state_t *a = &stepped.machine.channel[id], *b = &skipped.machine.channel[id];
            same = same && a->blocks == b->blocks && a->xacts == b->xacts && a->triggers_lost == b->triggers_lost;
        }
        if (!same) { differ++; }
    }
    check("random sleeps that end differently when skipped", differ, 0u);
}

int main(void)
{
    s_part = &vb_part_named("stm32u585")->bank;
    the_cpu_against_one_channel();
    channels_and_triggers();
    requests_and_peripherals();
    accesses_that_reach_no_bank();
    refusals();
    a_skipped_sleep_equals_a_stepped_one(3000u);
    if (s_failures == 0) { puts("bank model tests ok"); }
    return s_failures == 0 ? 0 : 1;
}
