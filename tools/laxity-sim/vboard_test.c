// the virtual board against the captures it is modelled on, and against its own truth record.

#include "scenarios.h"
#include "vboard.h"

#include <stdio.h>
#include <stdlib.h>

#define SRAM1 0x20010000u
#define SRAM2 0x20030000u
#define SRAM3 0x20049000u
#define SRAM4 0x28003000u
#define STRESS 12u

// the capture 20260919T223949Z-stress-fn-c1-v1-s1 of the quiet read loop. 1,219 of its 3,767 windows are in the lower of its two groups, and its passes start between 2,984,368 and 3,415,632 cycles apart, which is a grid of 3,200,000 cycles with every start up to 215,632 cycles late.
#define PASS_CYC          3200000u
#define PASS_LATE_CYC     215632u
#define RECORDED_WINDOWS  3767u
#define RECORDED_LOW      1219u

static const bank_program_t s_read_loop = { bank_read_loop, BANK_READ_LOOP_LENGTH, 1024u, 2u };
static const vb_part_t *s_part;
static int s_failures;
static uint32_t s_random = 1u;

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

static void open_board(uint32_t seed, uint32_t stack, uint32_t buffer, uint32_t tick_cyc)
{
    const vb_config_t config = { s_part, seed, { [BANK_STACK] = stack, [BANK_BUFFER] = buffer }, tick_cyc, LAXITY_SIM_TICK_COST_CYC };
    check("the board opens", vb_open(&config), true);
}

static vb_channel_t stress_in(uint32_t base, uint32_t period_cyc)
{
    return (vb_channel_t){ base, base + 256u, SRAM4, 256u, 0u, period_cyc, 4u, 8u };
}

// sleep until the next pass is due, as late as the recorded ones start. pass counts from 0.
static void sleep_to_pass(uint32_t pass, uint32_t opened)
{
    const uint32_t due = opened + pass * PASS_CYC + below(PASS_LATE_CYC + 1u);
    vb_sleep(qos_cyc_delta(qos_cyc_now(), due));
}

static void the_quiet_read_loop_falls_into_the_two_recorded_groups(void)
{
    const uint32_t windows = 4000u;
    uint32_t low = 0u, high = 0u;

    open_board(1u, SRAM1, SRAM1, LAXITY_SIM_TICK_PERIOD_CYC);
    const uint32_t opened = qos_cyc_now();
    for (uint32_t i = 0u; i < windows; ++i) {
        sleep_to_pass(i + 1u, opened);
        const uint32_t start = qos_cyc_now();
        check("a window runs", vb_run(&s_read_loop), true);
        const uint32_t length = qos_cyc_delta(start, qos_cyc_now());
        low += length == 107520u;
        high += length == 107520u + LAXITY_SIM_TICK_COST_CYC;
    }
    check("every window is in one of two groups", low + high, windows);
    const double share = 100.0 * low / windows, recorded = 100.0 * RECORDED_LOW / RECORDED_WINDOWS;
    printf("SIMULATED quiet read loop: %.1f%% of %u windows miss the periodic interrupt, %.1f%% of %u recorded ones\n",
           share, windows, recorded, RECORDED_WINDOWS);
    check("the share is within three points of the recorded one", share - recorded < 3.0 && recorded - share < 3.0, true);
}

static int by_value(const void *a, const void *b)
{
    const uint32_t x = *(const uint32_t *)a, y = *(const uint32_t *)b;
    return x < y ? -1 : x > y;
}

// the distance between the 10th and the 90th percentile of the windows of a synthetic stream whose stack shares a bank with a block every 3,200 cycles.
static uint32_t spread(uint32_t seed, bool restarts_the_timer)
{
    enum { PASSES = 200, LENGTH = 262144 };
    static bank_instr_t stream[LENGTH];
    static uint32_t length[PASSES];
    const bank_synthetic_t shape = { 1u, 4u, 3770u, 2178u, seed };
    const vb_channel_t channel = stress_in(SRAM2, 3200u);

    check("the synthetic stream is made", bank_synthetic(stream, LENGTH, &shape), true);
    s_random = seed;
    open_board(seed, SRAM2, SRAM1, LAXITY_SIM_TICK_PERIOD_CYC);
    check("the channel starts", vb_channel_set(STRESS, &channel), true);
    const uint32_t opened = qos_cyc_now();
    for (uint32_t i = 0u; i < PASSES; ++i) {
        sleep_to_pass(i + 1u, opened);
        if (restarts_the_timer) { check("the channel restarts", vb_channel_set(STRESS, &channel), true); }
        check("a window runs", vb_run(&(bank_program_t){ stream, LENGTH, 1u, 2u }), true);
        // the periodic interrupt adds the same to both, and is not what is asked here.
        length[i] = (uint32_t)(vb_truth()->length_cyc - vb_truth()->interrupt_cyc);
    }
    qsort(length, PASSES, sizeof length[0], by_value);
    return length[PASSES * 9 / 10] - length[PASSES / 10];
}

static void restarting_the_timer_narrows_the_windows(void)
{
    // the interrupts move a restarted pass off its phase too, so one stream can come out either way. the four together do not.
    uint32_t restarted = 0u, running = 0u;
    for (uint32_t seed = 1u; seed <= 4u; ++seed) {
        restarted += spread(seed, true);
        running += spread(seed, false);
    }
    printf("SIMULATED synthetic streams at 50 kHz: the windows of four streams spread %u cycles together with the trigger timer restarted before every pass and %u with it running\n",
           restarted, running);
    check("restarting the trigger timer narrows the spread", restarted < running, true);
}

static void a_wrap_inside_a_window_is_flagged(void)
{
    open_board(3u, SRAM1, SRAM1, 0u);
    // 1,000 cycles before the counter reads 0.
    vb_sleep(0u - 1000u - qos_cyc_now());
    const uint32_t start = qos_cyc_now();
    check("the window opens before the wrap", start, 0u - 1000u);
    check("a window runs", vb_run(&s_read_loop), true);
    const uint32_t end = qos_cyc_now();
    check("the wrap is flagged", qos_cyc_wrapped(start, end), true);
    check("the length is right across the wrap", qos_cyc_delta(start, end), 107520u);
    check("the truth agrees", vb_truth()->length_cyc, 107520u);
    const uint32_t next = qos_cyc_now();
    check("a window runs", vb_run(&s_read_loop), true);
    check("the window after it is not flagged", qos_cyc_wrapped(next, qos_cyc_now()), false);
}

static uint32_t s_ended;
static uint32_t s_ended_at;

static void note_block(uint8_t id)
{
    s_ended += id == STRESS;
    s_ended_at = qos_cyc_now();
    // the channels cannot change under the block that has just ended.
    check("a channel is not set inside an interrupt", vb_channel_set(id, NULL), false);
}

static void channels_run_between_windows_and_the_truth_counts_them(void)
{
    const vb_channel_t channel = stress_in(SRAM1, 1600u);

    open_board(4u, SRAM2, SRAM1, LAXITY_SIM_TICK_PERIOD_CYC);
    check("the channel starts", vb_channel_set(STRESS, &channel), true);
    check("a handler is taken", vb_on_block(STRESS, note_block, 40u), true);
    s_ended = 0u;
    const uint32_t before = qos_cyc_now();
    vb_sleep(1600000u);
    check("the clock runs while the CPU sleeps", qos_cyc_delta(before, qos_cyc_now()), 1600000u);
    // a trigger every 1,600 cycles from cycle 1,600 on, and the block of the last one has not ended.
    check("every block of the sleep was served", s_ended, 999u);
    check("the handler reads the clock of its own block", qos_cyc_delta(s_ended_at, qos_cyc_now()) < 1600u, true);

    s_ended = 0u;
    check("a window runs", vb_run(&s_read_loop), true);
    const vb_truth_t *truth = vb_truth();
    const uint64_t blocks = truth->blocks[STRESS];
    check("the truth counts the blocks of the window", blocks >= truth->length_cyc / 1600u && blocks <= truth->length_cyc / 1600u + 1u, true);
    check("and the handler saw them", s_ended + 1u >= blocks && s_ended <= blocks, true);
    check("a block is 64 transactions", (truth->xacts[STRESS] + 63u) / 64u >= blocks && truth->xacts[STRESS] / 64u <= blocks + 1u, true);
    check("the handlers cost what they were given", (truth->interrupt_cyc - s_ended * 40u) % LAXITY_SIM_TICK_COST_CYC, 0u);
    check("the truth knows the regions", truth->object_region[BANK_STACK] * 10u + truth->object_region[BANK_BUFFER], 21u);
    check("the CPU waited in the bank of the buffer", truth->cpu_wait_cyc[0] > 0u, true);
    check("and not in the bank of the stack", truth->cpu_wait_cyc[1], 0u);
}

static void illegal_requests_are_refused(void)
{
    const vb_config_t outside = { s_part, 1u, { 0x20000000u, 0x30000000u }, 0u, 0u };
    const vb_config_t starved = { s_part, 1u, { SRAM1, SRAM1 }, 200u, 200u };
    vb_channel_t c = stress_in(SRAM1, 1600u);

    check("an object outside every region", vb_open(&outside), false);
    check("a periodic interrupt that takes all the time", vb_open(&starved), false);
    open_board(5u, SRAM1, SRAM1, 0u);
    check("a channel GPDMA1 does not have", vb_channel_set(16u, &c), false);
    c.width = 3u;
    check("a width of three bytes", vb_channel_set(STRESS, &c), false);
    c = stress_in(0x2002FF80u, 1600u);
    check("a block across two regions", vb_channel_set(STRESS, &c), false);
    c = stress_in(SRAM1, 200u);
    check("the channel starts", vb_channel_set(STRESS, &c), true);
    check("handlers that take all the time", vb_on_block(STRESS, note_block, 200u), false);
    check("handlers that fit", vb_on_block(STRESS, note_block, 90u), true);
    // twice the rate would leave a period of 100 cycles, which 90 still fit into.
    check("a fault that fits", vb_fault_set(VB_FAULT_CHANNEL_FAST, STRESS, 1u), true);
    check("a fault on a channel GPDMA1 does not have", vb_fault_set(VB_FAULT_CHANNEL_FAST, 16u, 1u), false);
    check("a fault in a window that has run", vb_fault_set(VB_FAULT_PROGRAM_LONG, 0u, 0u), false);
    check("a move to no region", vb_object_set(BANK_STACK, 0u), false);
}

int main(void)
{
    s_part = vb_part_named(LAXITY_SIM_PART);
    the_quiet_read_loop_falls_into_the_two_recorded_groups();
    restarting_the_timer_narrows_the_windows();
    a_wrap_inside_a_window_is_flagged();
    channels_run_between_windows_and_the_truth_counts_them();
    illegal_requests_are_refused();
    if (s_failures == 0) { puts("virtual board tests ok"); }
    return s_failures == 0 ? 0 : 1;
}
