// a stand-in for a contract monitor, which shows that the virtual board offers what one needs. it is test code and not a draft of a runtime interface.
// it sees what firmware can see: the cycle counter, a call at the end of every block, and the address of an object.
#ifndef LAXITY_SIM_PROBE_MONITOR_H
#define LAXITY_SIM_PROBE_MONITOR_H

#include <stdint.h>

#define PROBE_OBJECTS 3u

#define PROBE_OBJECT 1u     // an object is outside the bank it was declared in
#define PROBE_RATE   2u     // the channel did not run at its declared rate
#define PROBE_LENGTH 4u     // the window was longer than declared

typedef struct {
    uint8_t object_region[PROBE_OBJECTS]; // 0 for an object that is not declared
    uint32_t period_cyc;            // of the channel, whose every period moves one block
    uint32_t longest_cyc;           // the window with the contention of the channel and every interrupt in it
    // what is tolerated beyond the declaration. blocks too many and too few are counted apart, because only contention makes a channel slower.
    uint32_t blocks_above;
    uint32_t blocks_below;
    uint32_t longer_cyc;
} probe_declaration_t;

void probe_declare(const probe_declaration_t *declaration);

// call at the end of every block of the channel, from its interrupt.
void probe_on_block(uint8_t id);

void probe_begin(void);

// returns the checks the window failed, as a sum of PROBE_ values.
unsigned probe_end(const uint32_t object_address[PROBE_OBJECTS]);

// how far the last window was from its declaration, before anything was tolerated. a negative value is on the safe side.
typedef struct {
    int32_t blocks_above;
    int32_t blocks_below;
    int32_t longer_cyc;
} probe_distance_t;
probe_distance_t probe_distance(void);

#endif
