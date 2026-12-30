#ifndef LAXITY_SIM_BANK_H
#define LAXITY_SIM_BANK_H

#include <stdbool.h>
#include <stdint.h>

// a cycle by cycle model of four SRAM banks shared by one CPU and one GPDMA requester. every number it returns is simulated and none of them is a measurement.

#define BANK_COUNT 4u
// a period that means the channel waits for a trigger that never comes.
#define BANK_ARMED UINT32_MAX

typedef enum { BANK_ALU, BANK_LOAD, BANK_STORE, BANK_BRANCH } bank_kind_t;

// regions use the firmware's numbers, 1 to 4 for SRAM1 to SRAM4.
typedef enum { BANK_STACK, BANK_BUFFER, BANK_DATA, BANK_DESCRIPTORS, BANK_OBJECTS } bank_object_t;

typedef struct {
    bank_kind_t kind;
    // the object a load or a store accesses, ignored for the other kinds.
    bank_object_t object;
    // set when the instruction before it is a load whose result it reads.
    bool uses_load;
} bank_instr_t;

// length instructions repeated iterations times. a length of 0 is no victim, and the run then ends when the first block has written its last word.
typedef struct {
    const bank_instr_t *instr;
    uint32_t length;
    uint32_t iterations;
} bank_program_t;

// one trigger releases one block on every channel. channels of 0 is no requester, and a period of 0 is a channel with no trigger, which starts its next block as soon as it can.
typedef struct {
    uint32_t xacts_per_block;
    uint32_t channels;
    uint32_t period_cyc;
} bank_requester_t;

typedef struct {
    uint64_t window_cyc;
    uint64_t blocks;
    uint64_t triggers_lost;
    // cycles in which the CPU asked bank i, which is region i + 1, and was not served.
    uint64_t cpu_wait_cyc[BANK_COUNT];
} bank_result_t;

// the two arbitration rules that can be taken out one at a time, so that the exam can show what each one carries.
#define BANK_KEEP_GRANT 1u
#define BANK_IDLE_CYCLE 2u
#define BANK_RULES      (BANK_KEEP_GRANT | BANK_IDLE_CYCLE)

// the requester is idle when the window opens and its first trigger arrives at phase_cyc, so a block already in flight at that moment is not modelled. returns false and leaves out alone when a region is not 1 to 4, a running requester has no transactions, or there is neither a victim nor a block to end the run.
bool bank_run(const bank_program_t *program, const bank_requester_t *requester,
              const uint8_t region[BANK_OBJECTS], uint32_t phase_cyc, unsigned rules,
              bank_result_t *out);

// one inner iteration of qos_read_loop at -O0, which loads eight words of the buffer.
#define BANK_READ_LOOP_LENGTH 78u
#define BANK_READ_LOOP_LOADS  8u
extern const bank_instr_t bank_read_loop[BANK_READ_LOOP_LENGTH];

#endif
