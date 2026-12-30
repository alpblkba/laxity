#ifndef LAXITY_BANK_H
#define LAXITY_BANK_H

#include <stdbool.h>
#include <stdint.h>

// a cycle by cycle model of four SRAM banks shared by one CPU and the two ports of a GPDMA. every number it returns is simulated and none of them is a measurement.

#define BANK_COUNT         4u
// GPDMA1 has 16 channels, and a channel keeps its number here.
#define BANK_CHANNELS      16u
// the 32 bytes of channels 12 to 15 as single bytes. AN5593 table 3 and RM0456 table 135 give channels 0 to 11 a FIFO of 8 bytes and channels 12 to 15 one of 32 bytes.
#define BANK_FIFO_XACTS    32u
// a period that means the channel waits for a trigger that never comes.
#define BANK_ARMED         UINT32_MAX
#define BANK_NEVER         UINT64_MAX

typedef enum { BANK_ALU, BANK_LOAD, BANK_STORE, BANK_BRANCH } bank_kind_t;
typedef enum { BANK_STACK, BANK_BUFFER, BANK_OBJECTS } bank_object_t;

typedef struct {
    bank_kind_t kind;
    // the object a load or a store accesses, ignored for the other kinds.
    bank_object_t object;
    // set when the instruction before it is a load whose result it reads.
    bool uses_load;
} bank_instr_t;

// length instructions repeated iterations times.
typedef struct {
    const bank_instr_t *instr;
    uint32_t length;
    uint32_t iterations;
} bank_program_t;

// one trigger releases one block. a period of 0 is a channel with no trigger, which starts its next block as soon as it can. regions use the firmware's numbers, 1 to 4 for SRAM1 to SRAM4.
typedef struct {
    uint32_t xacts_per_block;
    uint32_t period_cyc;
    uint8_t fifo_xacts;         // the channel's FIFO bytes divided by the width of a transaction
    uint8_t descriptor_words;   // read at the end of every block, 8 for a 2D node and 6 for a linear one
    uint8_t source;
    uint8_t destination;
    uint8_t descriptors;
} bank_channel_t;

typedef struct {
    bank_channel_t config;
    bool is_busy;
    bool has_remembered;        // one trigger that arrived while the channel was busy
    uint8_t fifo_head;
    uint8_t fifo_used;
    uint32_t to_read;
    uint32_t to_write;
    uint32_t to_fetch;
    uint64_t next_trigger;
    uint64_t writable_at[BANK_FIFO_XACTS];
    uint64_t blocks;
    uint64_t xacts;             // transactions whose write was served
    uint64_t triggers_lost;
} bank_channel_state_t;

typedef struct {
    uint8_t last;               // the requester served last, however long ago
    bool is_turning;            // the CPU is chosen and this bank spent the last cycle idle for it
    uint64_t cpu_served_at;
} bank_state_t;

typedef struct {
    uint64_t now;
    bool is_stepped;            // the banks have already served the cycle now names
    unsigned rules;
    bank_state_t bank[BANK_COUNT];
    bank_channel_state_t channel[BANK_CHANNELS];
    uint32_t channels_busy;     // one bit per channel, as in the two fields below
    uint32_t channels_waiting;  // for a trigger that will come
    uint32_t channels_completed; // a block ended and nobody has cleared the bit yet
    uint64_t next_trigger;      // the earliest of all channels
    uint8_t completed_channel;  // whose block ended in this cycle, or BANK_CHANNELS
    uint8_t port_channel[2];    // the channel whose beat the port offers, or BANK_CHANNELS
    uint8_t port_last[2];
    bool cpu_waits;             // a beat of the CPU has not been served
    uint8_t cpu_bank;
} bank_machine_t;

typedef struct {
    uint64_t window_cyc;
    uint64_t interrupt_cyc;
    // cycles in which the CPU asked bank i, which is region i + 1, and was not served.
    uint64_t cpu_wait_cyc[BANK_COUNT];
} bank_window_t;

// called with the machine's clock at the cycle the interrupt is taken, and returns the cycles the handler costs. it runs when a completed block is one of channels, or when the clock reaches alarm_cyc, and it has to clear what it served and move the alarm on.
typedef struct {
    uint32_t channels;
    uint64_t alarm_cyc;
    uint32_t (*take)(void *context);
    void *context;
} bank_interrupts_t;

// the two arbitration rules that can be taken out one at a time, so that the exam can show what each one carries.
#define BANK_KEEP_GRANT 1u
#define BANK_IDLE_CYCLE 2u
#define BANK_RULES      (BANK_KEEP_GRANT | BANK_IDLE_CYCLE)

void bank_open(bank_machine_t *machine, unsigned rules);

// put a channel into a new configuration with nothing in flight, its first trigger at first_trigger. NULL stops it. returns false and changes nothing when the configuration is not a legal one.
bool bank_channel_set(bank_machine_t *machine, unsigned id, const bank_channel_t *config, uint64_t first_trigger);

// the CPU runs the program from the current cycle. interrupts may be NULL. region holds 1 to 4 for every object. returns false on a program of no instructions, a region outside 1 to 4 or a window of limit_cyc cycles, which is where a program that interrupts starve ends.
bool bank_window(bank_machine_t *machine, const bank_program_t *program, const uint8_t region[BANK_OBJECTS],
                 bank_interrupts_t *interrupts, uint64_t limit_cyc, bank_window_t *out);

// the CPU sleeps until the clock reads until, and until the handler that runs then has returned. an interrupt that comes due in that last cycle is left for the window that follows. with skip the stretches in which the channels repeat themselves are not stepped through, and the state at the end is the same. a handler may not set a channel here.
void bank_sleep(bank_machine_t *machine, uint64_t until, bank_interrupts_t *interrupts, bool skip);

// whether two machines behave alike from their own clocks on, which leaves out the counters.
bool bank_same_state(const bank_machine_t *a, const bank_machine_t *b);

// one inner iteration of qos_read_loop at -O0, which loads eight words of the buffer.
#define BANK_READ_LOOP_LENGTH 78u
#define BANK_READ_LOOP_LOADS  8u
extern const bank_instr_t bank_read_loop[BANK_READ_LOOP_LENGTH];

// a synthetic instruction stream, which is not the inference and claims nothing about its access sequence. at every step it draws one arena load, one group of stack accesses or one instruction that accesses nothing, with the two densities in chances out of 65536. a group is runs times accesses in a row and four other instructions.
typedef struct {
    uint32_t runs;
    uint32_t accesses;
    uint32_t arena_per_65536;
    uint32_t stack_per_65536;
    uint32_t seed;
} bank_synthetic_t;

// fill out with length instructions, the same ones for the same shape. returns false on a seed of 0, an empty group or densities above one.
bool bank_synthetic(bank_instr_t *out, uint32_t length, const bank_synthetic_t *shape);

#endif
