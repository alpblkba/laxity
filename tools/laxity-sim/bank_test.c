// small cases of bank.c whose answers are worked out by hand beside each assertion.

#include "bank.h"

#include <stdio.h>

#define LENGTH(program) ((uint32_t)(sizeof(program) / sizeof((program)[0])))
#define LDR { BANK_LOAD, BANK_STACK, false }
#define STR { BANK_STORE, BANK_STACK, false }
#define ALU { BANK_ALU, BANK_STACK, false }
#define USE { BANK_ALU, BANK_STACK, true }
#define BCC { BANK_BRANCH, BANK_STACK, false }

static const uint8_t s_all_in_sram1[BANK_OBJECTS] = { 1u, 1u, 1u, 1u };
// the data and the descriptors in SRAM2, the victim in SRAM1.
static const uint8_t s_apart[BANK_OBJECTS] = { 1u, 1u, 2u, 2u };
static const bank_requester_t s_none = { 0u, 0u, 0u };
static const bank_requester_t s_ungated = { 64u, 1u, 0u };
static int s_failures;

static void check(const char *what, uint64_t got, uint64_t want)
{
    if (got != want) {
        fprintf(stderr, "FAIL %s: got %llu, expected %llu\n", what,
                (unsigned long long)got, (unsigned long long)want);
        s_failures++;
    }
}

static bank_result_t run(const bank_instr_t *instr, uint32_t length, uint32_t iterations,
                         const bank_requester_t *requester, const uint8_t *region, unsigned rules)
{
    const bank_program_t program = { instr, length, iterations };
    bank_result_t result = {0};
    if (!bank_run(&program, requester, region, 0u, rules, &result)) {
        fprintf(stderr, "FAIL a legal configuration was refused\n");
        s_failures++;
    }
    return result;
}

int main(void)
{
    const bank_instr_t plain[] = { LDR, USE, STR, ALU, BCC };
    const bank_instr_t one_load[] = { LDR };
    const bank_instr_t two_loads[] = { LDR, LDR };
    const bank_instr_t store_load[] = { STR, LDR };
    const bank_instr_t store_alu_load[] = { STR, ALU, LDR };
    const bank_instr_t load_alu_load[] = { LDR, ALU, LDR };
    const bank_instr_t alu[] = { ALU };
    const bank_instr_t late_loads[] = { ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, ALU, LDR, LDR };
    bank_result_t r;

    // five instructions, one more for the use of the load and one more for the taken branch.
    check("uncontended", run(plain, LENGTH(plain), 1u, &s_none, s_all_in_sram1, BANK_RULES).window_cyc, 7u);
    check("uncontended, ten times", run(plain, LENGTH(plain), 10u, &s_none, s_all_in_sram1, BANK_RULES).window_cyc, 70u);

    // cycle 0 serves port 0 and issues the load. cycle 1 has all three asking and port 1 follows port 0. cycle 2 has the CPU next after port 1, so the bank idles. cycle 3 serves the CPU, and an instruction after the load issues there.
    r = run(one_load, 1u, 1u, &s_ungated, s_all_in_sram1, BANK_RULES);
    check("one load against a block", r.window_cyc, 3u);
    check("one load waited in cycles 1 and 2", r.cpu_wait_cyc[0], 2u);
    // the same without the idle cycle is served in cycle 2.
    check("one load, no idle cycle", run(one_load, 1u, 1u, &s_ungated, s_all_in_sram1, BANK_KEEP_GRANT).window_cyc, 2u);

    // the second load issues in cycle 3, asks in cycle 4 right after the CPU was served, and keeps the bank.
    check("two adjacent loads", run(two_loads, 2u, 1u, &s_ungated, s_all_in_sram1, BANK_RULES).window_cyc, 4u);
    // without the kept grant cycle 4 serves port 0, cycle 5 port 1, cycle 6 idles and cycle 7 serves the second load.
    check("two adjacent loads, no kept grant", run(two_loads, 2u, 1u, &s_ungated, s_all_in_sram1, BANK_IDLE_CYCLE).window_cyc, 7u);

    // the store's beat is served in cycle 3 like the load's above. the load behind it cannot issue before that, asks in cycle 4 and keeps the bank.
    r = run(store_load, 2u, 1u, &s_ungated, s_all_in_sram1, BANK_RULES);
    check("a store and a load", r.window_cyc, 4u);
    check("a store and a load waited", r.cpu_wait_cyc[0], 2u);
    // the ALU instruction issues in cycle 1 while the store waits, so it costs nothing.
    check("a store does not hold an ALU instruction", run(store_alu_load, 3u, 1u, &s_ungated, s_all_in_sram1, BANK_RULES).window_cyc, 4u);
    // a load does hold it, to cycle 3. the second load issues in cycle 4 and asks in cycle 5, after port 0 was served in cycle 4. cycle 5 serves port 1, cycle 6 idles and cycle 7 serves the load.
    check("a load holds an ALU instruction", run(load_alu_load, 3u, 1u, &s_ungated, s_all_in_sram1, BANK_RULES).window_cyc, 7u);

    // a block of one word ends its data in cycle 1 and its descriptor in cycle 9. the first load issues in cycle 12 and asks in cycle 13, where the bank still belongs to port 1 and idles once. it is served in cycle 14, and the second load asks in cycle 15 and pays nothing.
    check("a load long after a block", run(late_loads, LENGTH(late_loads), 1u, &(bank_requester_t){ 1u, 1u, 1000u }, s_all_in_sram1, BANK_RULES).window_cyc, 15u);
    check("a load long after a block, no idle cycle", run(late_loads, LENGTH(late_loads), 1u, &(bank_requester_t){ 1u, 1u, 1000u }, s_all_in_sram1, BANK_KEEP_GRANT).window_cyc, 14u);

    r = run(plain, LENGTH(plain), 10u, &s_ungated, s_apart, BANK_RULES);
    check("a block in another bank costs nothing", r.window_cyc, 70u);
    check("and the CPU never waits for it", r.cpu_wait_cyc[0] + r.cpu_wait_cyc[1], 0u);

    // a block of four words takes 8 cycles of data and 8 of descriptor, so the channel is busy in cycles 0 to 15. the trigger at 10 is remembered and starts the second block at 16, which is busy to 31. the trigger at 20 is remembered for cycle 32 and the one at 30 is lost. last words are written in cycles 7, 23 and 39.
    r = run(alu, 1u, 41u, &(bank_requester_t){ 4u, 1u, 10u }, s_apart, BANK_RULES);
    check("blocks from remembered triggers", r.blocks, 3u);
    check("triggers lost", r.triggers_lost, 1u);
    // at a period of 20 no trigger finds the channel busy, and blocks end in cycles 7, 27 and 47.
    r = run(alu, 1u, 41u, &(bank_requester_t){ 4u, 1u, 20u }, s_apart, BANK_RULES);
    check("blocks at a period that fits", r.blocks, 2u);
    check("no trigger lost at a period that fits", r.triggers_lost, 0u);
    // two channels run one after another on one trigger, so blocks end in cycles 7 and 23.
    r = run(alu, 1u, 41u, &(bank_requester_t){ 4u, 2u, 1000u }, s_apart, BANK_RULES);
    check("two channels on one trigger", r.blocks, 2u);

    // one bank serves one read and one write per transaction, which is 2.001 cycles per transaction on the board in SRAM2 and SRAM4.
    check("the DMA alone", run(NULL, 0u, 0u, &(bank_requester_t){ 1024u, 1u, 0u }, s_all_in_sram1, BANK_RULES).window_cyc, 2048u);
    // a channel that is armed and never triggered moves nothing.
    r = run(one_load, 1u, 10u, &(bank_requester_t){ 64u, 1u, BANK_ARMED }, s_all_in_sram1, BANK_RULES);
    check("an armed channel", r.window_cyc, 10u);
    check("an armed channel completes no block", r.blocks, 0u);

    // 78 instructions, 26 uses of a load and one taken branch.
    r = run(bank_read_loop, BANK_READ_LOOP_LENGTH, 1024u, &s_none, s_all_in_sram1, BANK_RULES);
    check("1024 iterations of the read loop", r.window_cyc, 107520u);

    {
        const bank_program_t program = { one_load, 1u, 1u };
        const uint8_t outside[BANK_OBJECTS] = { 1u, 5u, 1u, 1u };
        bank_result_t untouched = { .window_cyc = 9u };
        check("a region that is not 1 to 4 is refused", bank_run(&program, &s_none, outside, 0u, BANK_RULES, &untouched), false);
        check("a block of no transactions is refused", bank_run(&program, &(bank_requester_t){ 0u, 1u, 0u }, s_all_in_sram1, 0u, BANK_RULES, &untouched), false);
        check("a refusal leaves the result alone", untouched.window_cyc, 9u);
    }

    if (s_failures == 0) { puts("bank model tests ok"); }
    return s_failures == 0 ? 0 : 1;
}
