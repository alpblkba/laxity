// a virtual board for code that runs on a host: one CPU, one GPDMA1, one periodic interrupt and one clock that never stops, around the bank model in bank.h.
// everything it reports is SIMULATED. qos_cyc_now, qos_cyc_delta and qos_cyc_wrapped read its clock with the declarations of platform/cortex-m33/counters_dwt.h, so code that includes that header needs no change. there is one board, as there is one on a desk, and it is not thread safe.
#ifndef LAXITY_VBOARD_H
#define LAXITY_VBOARD_H

#include "bank.h"

#include <stdbool.h>
#include <stdint.h>

#define VB_CLOCK_HZ 160000000u

// one interrupt every millisecond that costs about 235 cycles, read off the capture 20260919T223949Z-stress-fn-c1-v1-s1, whose quiet windows fall into two groups that far apart.
#define VB_TICK_PERIOD_CYC 160000u
#define VB_TICK_COST_CYC   235u

// a GPDMA1 channel copying block_bytes from source to destination once per trigger. a period of 0 is a channel with no trigger and BANK_ARMED one that waits for a trigger that never comes. the FIFO follows from the channel's number.
typedef struct {
    uint32_t source;
    uint32_t destination;
    uint32_t descriptors;
    uint32_t block_bytes;
    uint32_t period_cyc;
    uint8_t width;              // bytes per transaction, 1, 2 or 4
    uint8_t descriptor_words;   // 8 for a 2D node, 6 for a linear one
} vb_channel_t;

typedef enum {
    VB_FAULT_NONE,
    VB_FAULT_OBJECT_MOVED,      // target is a bank_object_t, which turns up in the next bank
    VB_FAULT_CHANNEL_FAST,      // target is a channel, which runs at twice the rate it is set to
    VB_FAULT_CHANNEL_SILENT,    // target is a channel, whose triggers stop
    VB_FAULT_PROGRAM_LONG,      // the program runs a tenth more iterations
    VB_FAULT_LINK_DOWN,         // the export link takes no bytes, so the ring fills and drops a record
} vb_fault_kind_t;

typedef struct {
    // what the counter reads when the board opens, and where in its period the periodic interrupt is, follow from this.
    uint32_t seed;
    uint32_t object_addr[BANK_OBJECTS];
    uint32_t tick_period_cyc;   // 0 is no periodic interrupt
    uint32_t tick_cost_cyc;
} vb_config_t;

// what happened in the last window, which code under test does not get to see on a real board.
typedef struct {
    uint64_t window;            // counted from 1
    uint64_t start_cyc;         // on a clock of 64 bits that starts at 0 when the board opens
    uint64_t length_cyc;
    uint64_t interrupt_cyc;
    uint64_t cpu_wait_cyc[BANK_COUNT];
    uint8_t object_region[BANK_OBJECTS];
    uint64_t blocks[BANK_CHANNELS];
    uint64_t xacts[BANK_CHANNELS];
    vb_fault_kind_t fault;      // the one that was active in it
} vb_truth_t;

// start the clock with every channel stopped and no fault. returns false when an object is not in SRAM1 to SRAM4 or the periodic interrupt would never let the CPU run.
bool vb_open(const vb_config_t *config);

// the CPU runs one window. returns false on an empty program, or on a window longer than the counter can measure.
bool vb_run(const bank_program_t *program);

// the CPU idles for this many cycles and the channels do not. an interrupt that is running at the end is finished first.
void vb_sleep(uint32_t cycles);

// stop the channel and start it again in this configuration, with its trigger timer at zero, as the firmware does. NULL only stops it. returns false and changes nothing on a configuration the channel does not have, or inside an interrupt.
bool vb_channel_set(uint8_t id, const vb_channel_t *channel);

// call handler at the end of every block of this channel, in an interrupt that costs cost_cyc. blocks that end while one is waiting are served by the same call, as with a flag that is already set. NULL takes the handler away. returns false when the interrupts together would leave the CPU no time.
bool vb_on_block(uint8_t id, void (*handler)(uint8_t id), uint32_t cost_cyc);

// put an object somewhere else, which on the firmware takes a reset for the stack. returns false outside SRAM1 to SRAM4.
bool vb_object_set(bank_object_t object, uint32_t address);

// where an object is, which running code knows from its own pointer.
uint32_t vb_object_address(bank_object_t object);

// SRAM1 to SRAM4 as 1 to 4, and 0 for an address in none of them.
uint8_t vb_region_of(uint32_t address);

// whether the export link takes bytes now.
bool vb_link_ready(void);

// switch a fault on from that window on, counted as in vb_truth_t, and take away the one before. returns false on a target the kind does not have, a window that has already run, or inside an interrupt.
bool vb_fault_set(vb_fault_kind_t kind, uint8_t target, uint64_t first_window);

const vb_truth_t *vb_truth(void);

#endif
