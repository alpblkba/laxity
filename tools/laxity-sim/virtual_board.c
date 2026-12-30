// the serial port of the firmware in firmware/stm32u585 on the STM32U585, without a board. the addresses, the knobs, the console alphabet and the status lines below are that firmware's, and another firmware needs a program of its own.
// it is a pseudo terminal that carries framed telemetry from the production writer at 50 passes per second, the status lines once a second, and the console alphabet.
//
//     virtual_board        prints the path of its port on standard output, and answers there until it is stopped
//
// LAXITY_PORT set to that path makes laxity console and laxity tui --serial talk to it. every window it reports is SIMULATED by the bank model, which the header frame and the inference line both say. a key it cannot honour changes nothing, so laxity console reports it as not confirmed: the inference and the DMA as victims, the arena slots, the byte pool as a stack, the ballast and the network.

#define _XOPEN_SOURCE 600
#define _DARWIN_C_SOURCE
#define _DEFAULT_SOURCE

#include "memory_map.h"
#include "qos/telemetry.h"
#include "scenarios.h"
#include "vboard.h"

#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

#define HEADER_ORIGIN_SIMULATED (1u << 2)

// the exporter wakes every 10 ms, a pass starts every other time, and a pass starts up to 215,632 cycles late, as in the capture scenarios.h names.
#define TICK_NS          10000000L
#define TICKS_PER_PASS   2u
#define TICKS_PER_STATUS 100u
#define PASS_CYC         3200000u
#define PASS_LATE_CYC    215632u

#define SWEEP_BW         0u
#define SWEEP_NONE       7u
#define NO_POINT         0xFFu
#define REPS             8u
#define READ_LOOP_LOADS  8192u
#define LOADS_PER_ITERATION 8u
#define M2M_CHANNEL      1u
#define M2M_BYTES        16384u
#define M2M_NODE         0x20058000u

// where the firmware puts things, by region from SRAM1 on. nothing of the victim is ever in SRAM4.
static const uint32_t s_arena[] = { 0x20002000u, 0x20030000u, 0x20040000u };
static const uint32_t s_data[] = { 0x2000B000u, 0x2003A000u, 0x20050000u, 0x28000000u };
static const uint32_t s_nodes[] = { 0x2000E000u, 0x2003E000u, 0x2004B000u, 0x28003000u };
static const uint32_t s_buffer[] = { 0x20010000u, 0x2003F000u, 0x20049000u };
static const uint32_t s_buffer_bytes[] = { 128u * 1024u, 4096u, 4096u };
// a page less the 1 KiB guard below it.
static const uint32_t s_stack[] = { 0x2000F400u, 0x2003D400u, 0x2004C400u };

typedef struct {
    uint8_t stack_region;
    uint8_t buffer_region;
    uint8_t footprint;          // 1 KiB shifted left by this
    uint8_t sweep;
    uint8_t data_region;
    uint8_t node_region;
    uint8_t is_m2m_held;
    uint32_t loads;
} knobs_t;

static const knobs_t s_defaults = { 1u, 1u, 2u, SWEEP_BW, 3u, 3u, 0u, READ_LOOP_LOADS };

static struct {
    int port;
    knobs_t knobs;
    uint32_t boots;
    uint32_t random;
    uint32_t opened, passes_started;
    uint8_t point;              // the one the channels are set to
    uint8_t schedule[REPS * (1u + SWEEP_MAX_POINTS)];
    uint32_t entries, entry;
    uint32_t words, repeats;    // of the buffer, as the pass that is running reads it
    uint32_t cycles, rounds;
    bool is_block_done[BANK_CHANNELS];
    uint32_t blocks_seen;
} s;

static uint32_t below(uint32_t limit)
{
    s.random ^= s.random << 13;
    s.random ^= s.random >> 17;
    s.random ^= s.random << 5;
    return s.random % limit;
}

// a port that nobody reads loses bytes, as the ST-LINK's does once its buffer is full.
static void send(const uint8_t *data, size_t size)
{
    while (size > 0u) {
        const ssize_t sent = write(s.port, data, size);
        if (sent < 0 && errno == EINTR) { continue; }
        if (sent <= 0) { return; }
        data += sent;
        size -= (size_t)sent;
    }
}

static void say(const char *format, ...)
{
    char line[512];
    va_list args;

    va_start(args, format);
    const int size = vsnprintf(line, sizeof line, format, args);
    va_end(args);
    if (size <= 0 || (size_t)size >= sizeof line) { return; }
    // the firmware breaks the frame magic up in its text too, so that no line opens a frame.
    for (char *magic = line; (magic = strstr(magic, "LX")) != NULL;) { magic[1] = 'x'; }
    send((const uint8_t *)line, (size_t)size);
}

static void note_block(uint8_t id) { s.is_block_done[id] = true; }

// as the firmware counts them: a flag per channel that is looked at once per pass, so blocks that end between two looks count once.
static uint32_t blocks_seen(void)
{
    for (uint32_t id = LAXITY_SIM_STRESS_CHANNEL; id < LAXITY_SIM_STRESS_CHANNEL + LAXITY_SIM_STRESS_CHANNELS; ++id) {
        s.blocks_seen += s.is_block_done[id];
        s.is_block_done[id] = false;
    }
    return s.blocks_seen;
}

static void must(bool is_ok, const char *what)
{
    if (!is_ok) {
        fprintf(stderr, "virtual_board: the board model refused %s\n", what);
        exit(1);
    }
}

// what a reset leaves is what is held in SRAM4, which here is the stack's region.
static void boot(uint8_t stack_region)
{
    uint8_t labels = 0u;
    const qos_placement_t *table = laxity_sim_placements("stm32u585", &labels);

    s.knobs = s_defaults;
    s.knobs.stack_region = stack_region;
    s.boots++;
    const vb_config_t config = {
        vb_part_named(LAXITY_SIM_PART), s.boots, { [BANK_STACK] = s_stack[stack_region - 1u], [BANK_BUFFER] = s_buffer[0] }, LAXITY_SIM_TICK_PERIOD_CYC, LAXITY_SIM_TICK_COST_CYC,
    };
    must(vb_open(&config), "its configuration");
    for (uint8_t id = LAXITY_SIM_STRESS_CHANNEL; id < LAXITY_SIM_STRESS_CHANNEL + LAXITY_SIM_STRESS_CHANNELS; ++id) { must(vb_on_block(id, note_block, 0u), "a handler"); }
    qos_telemetry_init(LAXITY_SIM_CLOCK_HZ, LAXITY_SIM_CLOCK_HZ, HEADER_ORIGIN_SIMULATED);
    qos_telemetry_set_placements(table, labels);
    s.random = s.boots;
    s.opened = qos_cyc_now();
    s.passes_started = 0u;
    s.point = NO_POINT;
    s.entries = s.entry = 0u;
    s.cycles = s.rounds = s.blocks_seen = 0u;
    memset(s.is_block_done, 0, sizeof s.is_block_done);
}

static void set_m2m(void)
{
    const uint32_t source = s_arena[(s.knobs.data_region - 1u) % 3u] + 4096u;
    const vb_channel_t channel = { source, source + M2M_BYTES, M2M_NODE, M2M_BYTES, 0u, 0u, 4u, 6u };

    must(vb_channel_set(M2M_CHANNEL, s.knobs.is_m2m_held ? &channel : NULL), "the held channel");
}

static void set_point(uint8_t point)
{
    if (point == s.point) { return; }
    s.point = point;
    bank_channel_t asked = {0};
    const uint32_t channels = laxity_sim_sweep_point(s.knobs.sweep, point, &asked);
    for (uint32_t i = 0u; i < LAXITY_SIM_STRESS_CHANNELS; ++i) {
        const uint32_t source = s_data[s.knobs.data_region - 1u] + i * 1024u;
        const uint8_t width = laxity_sweeps[s.knobs.sweep].pt[channels == 0u ? 0u : point - 1u].width;
        const vb_channel_t channel = {
            source, source + 0x1800u, s_nodes[s.knobs.node_region - 1u] + i * 32u, asked.xacts_per_block * width, 0u, asked.period_cyc, width, 8u,
        };
        must(vb_channel_set((uint8_t)(LAXITY_SIM_STRESS_CHANNEL + i), i < channels ? &channel : NULL), "a sweep point");
    }
}

// the knobs are read once per round, so a key never lands between a schedule and the cells it holds.
static void start_round(void)
{
    const uint32_t region = s.knobs.buffer_region - 1u;
    const uint32_t cells = 1u + laxity_sweeps[s.knobs.sweep].points;
    const uint32_t bytes = 1024u << s.knobs.footprint;

    s.words = (bytes < s_buffer_bytes[region] ? bytes : s_buffer_bytes[region]) / 4u;
    s.repeats = s.knobs.loads / s.words;
    if (s.repeats == 0u) { s.repeats = 1u; }
    must(vb_object_set(BANK_BUFFER, s_buffer[region]), "the buffer's address");
    set_m2m();
    s.point = NO_POINT;
    s.entries = REPS * cells;
    s.entry = 0u;
    for (uint32_t i = 0u; i < s.entries; ++i) { s.schedule[i] = (uint8_t)(i % cells); }
    for (uint32_t i = s.entries - 1u; i > 0u; --i) {
        const uint32_t j = below(i + 1u);
        const uint8_t kept = s.schedule[i];
        s.schedule[i] = s.schedule[j];
        s.schedule[j] = kept;
    }
}

static void run_pass(void)
{
    if (s.entry == s.entries) {
        s.rounds += s.entries != 0u;
        start_round();
    }
    const uint8_t point = s.schedule[s.entry++];
    set_point(point);
    const uint32_t start = qos_cyc_now();
    must(vb_run(&(bank_program_t){ bank_read_loop, BANK_READ_LOOP_LENGTH, s.words * s.repeats / LOADS_PER_ITERATION, 2u }), "a window");
    const uint32_t end = qos_cyc_now();
    s.cycles = qos_cyc_delta(start, end);
    const qos_infer_record_t record = {
        .release_cyc = start,
        .exec_cyc = s.cycles,
        .aggr_progress = blocks_seen(),
        .region_id = vb_region_of(vb_object_address(BANK_BUFFER)),
        .aggressor_idx = (uint16_t)(point << 8 | (point != 0u ? s.knobs.data_region : 0u)),
        .flags = qos_cyc_wrapped(start, end) ? QOS_FLAG_CYCCNT_WRAP : 0u,
    };
    (void)qos_telemetry_push(&record);
    vb_sleep(qos_cyc_delta(qos_cyc_now(), s.opened + ++s.passes_started * PASS_CYC + below(PASS_LATE_CYC + 1u)));
}

static void press(char key)
{
    knobs_t *k = &s.knobs;

    switch (key) {
    // the only victim there is.
    case 'r': break;
    case 'o': k->sweep = SWEEP_NONE; break;
    case '0': case '1': case '2': case '3': case '4': case '5': case '6': k->sweep = (uint8_t)(key - '0'); break;
    case 'a': case 'b': case 'c': k->data_region = (uint8_t)(1 + key - 'a'); break;
    // the held channel has no buffers in SRAM4, so the two do not go together.
    case 'd': if (k->is_m2m_held) { return; } k->data_region = 4u; break;
    case 'M': if (k->data_region == 4u) { return; } k->is_m2m_held = 1u; break;
    case 'N': k->is_m2m_held = 0u; break;
    case 'P': case 'Q': case 'R': case 'S': k->node_region = (uint8_t)(1 + key - 'P'); break;
    case 'X': case 'Y': case 'Z': k->buffer_region = (uint8_t)(1 + key - 'X'); break;
    case 'A': case 'B': case 'C': case 'D': case 'E': case 'F': case 'G': case 'H': k->footprint = (uint8_t)(key - 'A'); break;
    case 'l': k->loads = READ_LOOP_LOADS / 2u; break;
    case 'L': k->loads = READ_LOOP_LOADS; break;
    case 'j': case 'k': case 'n': {
        const uint8_t region = key == 'j' ? 1u : key == 'k' ? 2u : 3u;
        if (region != k->stack_region) { boot(region); }
        return;
    }
    default: return;
    }
    // the next pass starts a new round, so what the status line says is what the records after it are.
    s.entry = s.entries = 0u;
}

// the lines of laxity_export_entry in app_threadx.c, field by field. tools/laxity-sim/virtual_board_test.py compares the names.
static void say_status(void)
{
    const knobs_t *k = &s.knobs;
    const laxity_sim_sweep_t *sweep = &laxity_sweeps[k->sweep];
    const uint8_t point = s.point == NO_POINT ? 0u : s.point;
    const bool has_rate = point != 0u && sweep->pt[point - 1u].trigger_hz != 0u && sweep->pt[point - 1u].trigger_hz != QOS_STRESS_TRIGGER_ARMED;
    const uint32_t channels = point != 0u ? sweep->pt[point - 1u].channels : 0u;
    const uint32_t width = point != 0u ? sweep->pt[point - 1u].width : 0u;
    const uint32_t block = point != 0u ? sweep->pt[point - 1u].block_bytes : 0u;
    const uint32_t hz = point != 0u ? sweep->pt[point - 1u].trigger_hz : 0u;

    // no inference runs here, so there is no class and no verdict.
    say("infer mode=simulated rc=0 cycles=%u class=0(none) expect=0(none) SIMULATED-no-verdict mismatch=0 pass=%u dma=1/%u opt=-O0\r\n",
        s.cycles, s.rounds, s.blocks_seen);
    say("placement ok=1 span=0x%08x..0x%08x s1=0x%08x s2=0x%08x s3=0x%08x s2b=0x%08x ctl=0x%08x bytes=%u"
        " stack_src=%u stack_addr=0x%08x stack_region=%u ballast=0 ballast_addr=0x%08x\r\n",
        0x20002000u, 0x20057000u, s_arena[0], s_arena[1], s_arena[2], 0x20039000u, s_arena[0], 2944u, k->stack_region,
        vb_object_address(BANK_STACK), vb_region_of(vb_object_address(BANK_STACK)), 0u);
    say("stress victim=read m2m=%u stack=%u arena=1 desc=%u(0x%08x) vregion=%u vwords=%u vpasses=%u vloads=%u "
        "sweep=%s region=%u ok=1 point=%u/%u chan=%u width=%u block=%u stride=%u hz=%u Bps=%u xps=%u run=%u xfer=%u shw=0 sguard=0\r\n",
        k->is_m2m_held, k->stack_region, k->node_region, s_nodes[k->node_region - 1u], k->buffer_region, s.words, s.repeats,
        s.words * s.repeats, sweep->name, k->data_region, point, sweep->points, channels, width, block,
        point != 0u ? sweep->pt[point - 1u].stride : 0u, hz, has_rate ? block * hz * channels : 0u,
        has_rate ? block / width * hz * channels : 0u, point != 0u, s.blocks_seen);
    say("sensors acc=0 env=0(inst0) samples=0 window=filling peak_mg=0 temp_c=0.0 mic=0 bufs=0 mic_peak=0\r\n");
    say("net started=0 export=0 rc=0 ip=0.0.0.0 sent=0 failed=0\r\n");
    say("telemetry v%u cyccnt_hz=%u stall_avail=0 null_read_med=0 null_read_p99=0 null_push_med=0 null_push_p99=0 n=0\r\n",
        QOS_TELEMETRY_VERSION, LAXITY_SIM_CLOCK_HZ);
}

static bool open_port(void)
{
    struct termios raw;

    s.port = posix_openpt(O_RDWR | O_NOCTTY);
    if (s.port < 0 || grantpt(s.port) != 0 || unlockpt(s.port) != 0) { return false; }
    const char *path = ptsname(s.port);
    // this end stays open, so that a reader that closes the port leaves it raw and there for the next one.
    const int held = path == NULL ? -1 : open(path, O_RDWR | O_NOCTTY);
    if (held < 0 || tcgetattr(held, &raw) != 0) { return false; }
    cfmakeraw(&raw);
    if (tcsetattr(held, TCSANOW, &raw) != 0 || fcntl(s.port, F_SETFL, O_NONBLOCK) != 0) { return false; }
    printf("%s\n", path);
    return fflush(stdout) == 0;
}

int main(void)
{
    static uint8_t frame[512];
    struct timespec due;

    if (!open_port()) {
        fprintf(stderr, "virtual_board: cannot open a pseudo terminal: %s\n", strerror(errno));
        return 1;
    }
    fprintf(stderr, "virtual_board: every number on this port is SIMULATED\n");
    boot(s_defaults.stack_region);
    clock_gettime(CLOCK_MONOTONIC, &due);
    for (uint32_t tick = 1u;; ++tick) {
        char key;
        // one key per tick, as the exporter polls.
        if (read(s.port, &key, 1u) == 1) { press(key); }
        if (tick % TICKS_PER_PASS == 0u) { run_pass(); }
        for (size_t used; (used = qos_telemetry_drain(frame, sizeof frame)) > 0u;) { send(frame, used); }
        if (tick % TICKS_PER_STATUS == 0u) { say_status(); }

        due.tv_nsec += TICK_NS;
        if (due.tv_nsec >= 1000000000L) {
            due.tv_nsec -= 1000000000L;
            due.tv_sec++;
        }
        struct timespec now;
        clock_gettime(CLOCK_MONOTONIC, &now);
        const long left = (due.tv_sec - now.tv_sec) * 1000000000L + due.tv_nsec - now.tv_nsec;
        // a machine that was asleep starts again from now rather than running the lost ticks one after another.
        if (left < -1000000000L) { due = now; }
        if (left > 0) { nanosleep(&(struct timespec){ left / 1000000000L, left % 1000000000L }, NULL); }
    }
}
