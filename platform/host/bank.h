#ifndef LAXITY_BANK_H
#define LAXITY_BANK_H

#include <stdbool.h>
#include <stdint.h>

// a cycle by cycle model of SRAM banks shared by one CPU and the ports of one or two DMA controllers. how many there are of each is a fact about a part, which the files under parts/ hold. every number it returns is simulated and none of them is a measurement.

// what the arrays have room for, and not what a part has.
#define BANK_MAX_BANKS       8u
#define BANK_MAX_CONTROLLERS 2u
#define BANK_MAX_PORTS       (2u * BANK_MAX_CONTROLLERS)
// a channel of the second controller has this added to its number.
#define BANK_PER_CONTROLLER  16u
#define BANK_CHANNELS        (BANK_MAX_CONTROLLERS * BANK_PER_CONTROLLER)
// transactions of one byte in the longest FIFO.
#define BANK_FIFO_XACTS      32u
// a period that means the channel waits for a trigger that never comes.
#define BANK_ARMED         UINT32_MAX
#define BANK_NEVER         UINT64_MAX

// a DMA controller reads its data through port 0 and writes data and reads descriptors through port 1.
typedef struct {
    uint8_t channels;
    uint8_t fifo_bytes[BANK_PER_CONTROLLER];
} bank_controller_t;

// the facts about a part that change a window. banks are numbered from 1, as regions are.
typedef struct {
    uint8_t banks;
    uint8_t controllers;
    bank_controller_t controller[BANK_MAX_CONTROLLERS];
    uint8_t write_latency_cyc;  // a word that was read can be written this many cycles later
} bank_part_t;

typedef enum { BANK_ALU, BANK_LOAD, BANK_STORE, BANK_BRANCH } bank_kind_t;

// a program numbers the objects it accesses and gives them names, up to this many.
#define BANK_OBJECTS 8u
// what the read loop and the synthetic streams call theirs.
enum { BANK_STACK, BANK_BUFFER };
// the object of an access that reaches no bank, such as a literal in flash or a register of the core. it takes a cycle and waits for nothing.
#define BANK_NOWHERE 0xFFu

typedef struct {
    bank_kind_t kind;
    // the object a load or a store accesses, ignored for the other kinds.
    uint8_t object;
    // set when the instruction before it is a load whose result it reads.
    bool uses_load;
} bank_instr_t;

// length instructions repeated iterations times.
typedef struct {
    const bank_instr_t *instr;
    uint32_t length;
    uint32_t iterations;
    uint32_t objects;           // the instructions name the objects below this
} bank_program_t;

// the source or the destination of a channel that is a peripheral register, which no bank serves. the port's cycle to it is taken as one, which is a simplification: the bus behind it can take longer and hold the port.
#define BANK_PERIPHERAL 0u

// one trigger releases one block, or the next xacts_per_request transactions of the block when that is not 0, and the descriptor is read when the block ends. a trigger that finds the one before it still being read is remembered once. a period of 0 is a channel with no trigger, which reads on as soon as it can.
typedef struct {
    uint32_t xacts_per_block;
    uint32_t xacts_per_request; // a divisor of xacts_per_block, or 0 for the whole block
    uint32_t period_cyc;
    uint8_t width;              // bytes per transaction, 1, 2 or 4, which with the channel's FIFO says how many it holds
    uint8_t descriptor_words;   // read at the end of every block, 8 for a 2D node and 6 for a linear one
    uint8_t source;
    uint8_t destination;
    uint8_t descriptors;
} bank_channel_t;

typedef struct {
    bank_channel_t config;
    bool has_remembered;        // one trigger that arrived while the one before it was still being read
    uint8_t fifo_xacts;         // the channel's FIFO bytes divided by the width of a transaction
    uint8_t fifo_head;
    uint8_t fifo_used;
    uint32_t to_request;        // of the block, not released by a trigger yet
    uint32_t to_read;           // released and not read yet
    uint32_t to_write;          // of the block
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
    const bank_part_t *part;
    bank_state_t bank[BANK_MAX_BANKS];
    bank_channel_state_t channel[BANK_CHANNELS];
    uint32_t channels_busy;     // with something to read, write or fetch, one bit per channel as in the two fields below
    uint32_t channels_waiting;  // for a trigger that will come
    uint32_t channels_completed; // a block ended and nobody has cleared the bit yet
    uint64_t next_trigger;      // the earliest of all channels
    uint32_t completed_now;     // whose blocks ended in this cycle, one per controller at most
    uint8_t port_channel[BANK_MAX_PORTS]; // the channel whose beat the port offers, or BANK_CHANNELS. ports 2 and 3 are the second controller's
    uint8_t port_last[BANK_MAX_PORTS];    // counted inside its controller
    bool cpu_waits;             // a beat of the CPU has not been served
    uint8_t cpu_bank;
} bank_machine_t;

typedef struct {
    uint64_t window_cyc;
    uint64_t interrupt_cyc;
    // cycles in which the CPU asked bank i, which is region i + 1, and was not served.
    uint64_t cpu_wait_cyc[BANK_MAX_BANKS];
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

// part has to outlive the machine.
void bank_open(bank_machine_t *machine, const bank_part_t *part, unsigned rules);

// whether the part has a channel of this number.
bool bank_has_channel(const bank_part_t *part, unsigned id);

// put a channel into a new configuration with nothing in flight, its first trigger at first_trigger. NULL stops it. returns false and changes nothing when the configuration is not a legal one or the part has no such channel.
bool bank_channel_set(bank_machine_t *machine, unsigned id, const bank_channel_t *config, uint64_t first_trigger);

// the CPU runs the program from the current cycle. interrupts may be NULL. region holds a bank for every object of the program. returns false on a program of no instructions, a bank the part does not have or a window of limit_cyc cycles, which is where a program that interrupts starve ends.
bool bank_window(bank_machine_t *machine, const bank_program_t *program, const uint8_t *region,
                 bank_interrupts_t *interrupts, uint64_t limit_cyc, bank_window_t *out);

// the CPU sleeps until the clock reads until, and until the handler that runs then has returned. an interrupt that comes due in that last cycle is left for the window that follows. with skip the stretches in which the channels repeat themselves are not stepped through, and the state at the end is the same. a handler may not set a channel here.
void bank_sleep(bank_machine_t *machine, uint64_t until, bank_interrupts_t *interrupts, bool skip);

// whether two machines behave alike from their own clocks on, which leaves out the counters.
bool bank_same_state(const bank_machine_t *a, const bank_machine_t *b);

// one inner iteration of qos_read_loop in bench/kernels at -O0, which loads eight words of the buffer.
#define BANK_READ_LOOP_LENGTH 78u
#define BANK_READ_LOOP_LOADS  8u
extern const bank_instr_t bank_read_loop[BANK_READ_LOOP_LENGTH];

// read a program file, which tools/laxity-sim/record.py writes and describes. the instructions are allocated and the caller frees them. returns false on a file that is not whole or holds anything unknown, and says what is wrong in problem.
typedef struct {
    bank_program_t program;     // of one iteration
    char object[BANK_OBJECTS][24];
    uint64_t quiet_cyc;         // what the recorder counted, with nothing beside it
} bank_recording_t;
bool bank_recording_load(const char *path, bank_recording_t *out, const char **problem);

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
