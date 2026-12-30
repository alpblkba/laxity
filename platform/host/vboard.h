// a virtual board for code that runs on a host: the CPU, the memory regions and the DMA of one part, one periodic interrupt and one clock that never stops, around the bank model in bank.h.
// everything it reports is SIMULATED. it implements include/qos/port.h, with its own clock and the regions of the part that is open, so code that includes only that header needs no change. there is one board, as there is one on a desk, and it is not thread safe.
#ifndef LAXITY_VBOARD_H
#define LAXITY_VBOARD_H

#include "part.h"

#include <stdbool.h>
#include <stdint.h>

// whether an address is in the peripheral region of the ARMv8-M memory map, 0x40000000 to 0x5FFFFFFF, which is where a channel's source or destination can be instead of in a memory region. no bank serves it, and the port's cycle to it is taken as one.
#define VB_IS_PERIPHERAL(address) ((uint32_t)(address) >> 29 == 2u)

// a DMA channel moving block_bytes from source to destination, all of them on one trigger or request_bytes of them on each, and reading its descriptor at the end of the block. a period of 0 is a channel with no trigger and BANK_ARMED one that waits for a trigger that never comes. the FIFO follows from the channel's number.
typedef struct {
    uint32_t source;
    uint32_t destination;
    uint32_t descriptors;
    uint32_t block_bytes;
    uint32_t request_bytes;     // 0 for the whole block
    uint32_t period_cyc;
    uint8_t width;              // bytes per transaction, 1, 2 or 4
    uint8_t descriptor_words;   // 8 for a 2D node, 6 for a linear one
} vb_channel_t;

typedef enum {
    VB_FAULT_NONE,
    VB_FAULT_OBJECT_MOVED,      // target is an object, which turns up in the next bank
    VB_FAULT_CHANNEL_FAST,      // target is a channel, which runs at twice the rate it is set to
    VB_FAULT_CHANNEL_SILENT,    // target is a channel, whose triggers stop
    VB_FAULT_PROGRAM_LONG,      // the program runs a tenth more iterations
    VB_FAULT_LINK_DOWN,         // the export link takes no bytes, so the ring fills and drops a record
} vb_fault_kind_t;

typedef struct {
    const vb_part_t *part;
    // what the counter reads when the board opens, and where in its period the periodic interrupt is, follow from this.
    uint32_t seed;
    uint32_t object_addr[BANK_OBJECTS]; // by the program's numbers, and 0 for an object there is not
    // a fact about the firmware image and not about the part.
    uint32_t tick_period_cyc;   // 0 is no periodic interrupt
    uint32_t tick_cost_cyc;
} vb_config_t;

// what happened in the last window, which code under test does not get to see on a real board.
typedef struct {
    uint64_t window;            // counted from 1
    uint64_t start_cyc;         // on a clock of 64 bits that starts at 0 when the board opens
    uint64_t length_cyc;
    uint64_t interrupt_cyc;
    uint64_t cpu_wait_cyc[BANK_MAX_BANKS]; // of region i + 1
    uint8_t object_region[BANK_OBJECTS]; // 0 for an object there is not
    uint64_t blocks[BANK_CHANNELS];
    uint64_t xacts[BANK_CHANNELS];
    uint64_t lost[BANK_CHANNELS];   // triggers and requests that found one already remembered
    vb_fault_kind_t fault;      // the one that was active in it
} vb_truth_t;

// start the clock with every channel stopped and no fault. returns false when an object is in no region of the part or the periodic interrupt would never let the CPU run.
bool vb_open(const vb_config_t *config);

// the CPU runs one window. returns false on an empty program, on one that names an object there is not, or on a window longer than the counter can measure.
bool vb_run(const bank_program_t *program);

// the CPU idles for this many cycles and the channels do not. an interrupt that is running at the end is finished first.
void vb_sleep(uint32_t cycles);

// stop the channel and start it again in this configuration, with its trigger timer at zero, as the firmware does. NULL only stops it. returns false and changes nothing on a configuration the channel does not have, or inside an interrupt.
bool vb_channel_set(uint8_t id, const vb_channel_t *channel);

// call handler at the end of every block of this channel, in an interrupt that costs cost_cyc. blocks that end while one is waiting are served by the same call, as with a flag that is already set. NULL takes the handler away. returns false when the interrupts together would leave the CPU no time.
bool vb_on_block(uint8_t id, void (*handler)(uint8_t id), uint32_t cost_cyc);

// put an object somewhere else, which on the firmware takes a reset for the stack. returns false outside the regions.
bool vb_object_set(uint8_t object, uint32_t address);

// where an object is, which running code knows from its own pointer.
uint32_t vb_object_address(uint8_t object);

// the number of the region an address is in, and 0 for an address in none of them.
uint8_t vb_region_of(uint32_t address);

// whether the export link takes bytes now.
bool vb_link_ready(void);

// switch a fault on from that window on, counted as in vb_truth_t, and take away the one before. returns false on a target the kind does not have, a window that has already run, or inside an interrupt.
bool vb_fault_set(vb_fault_kind_t kind, uint8_t target, uint64_t first_window);

const vb_truth_t *vb_truth(void);

#endif
