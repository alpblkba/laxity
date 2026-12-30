// what this library asks of the thing it runs on: a cycle counter and a table of memory regions. platform/cortex-m33 and platform/stm32u5 implement it for the board, and platform/host for the virtual board.
// code under runtime/ and bench/kernels/ includes this, the other headers beside it and the C library, and nothing else.
#ifndef LAXITY_QOS_PORT_H
#define LAXITY_QOS_PORT_H

#include <stdbool.h>
#include <stdint.h>

uint32_t qos_cyc_now(void);

// correct across one wrap of the 32 bit counter and wrong across two. unsigned subtraction carries the single wrap for free. two wraps are out of contract rather than handled: at 160 MHz that is 53.7 s between the two reads, and any interval that long is not an inference measurement.
uint32_t qos_cyc_delta(uint32_t start, uint32_t end);

// true when the counter wrapped between the two reads, which is what QOS_FLAG_CYCCNT_WRAP records. the delta is still right in that case, so this reports the condition rather than correcting for it, and it cannot see a second wrap any more than qos_cyc_delta() can.
bool qos_cyc_wrapped(uint32_t start, uint32_t end);

typedef struct {
    uint8_t     id;
    const char *name;
    uint32_t    base;
    uint32_t    size;
    const char *domain;    // which power and clock domain the region sits in
    const char *port;      // bus matrix slave port, empty until RM0456 is read
    uint16_t    rel_cost;  // 1000 everywhere until measurement replaces it
    uint8_t     activation_target;  // 0 for a region this project does not place arenas in
} qos_mem_region_t;

// the region with this id, or a null pointer.
const qos_mem_region_t *qos_mem_region(uint8_t id);

#endif // LAXITY_QOS_PORT_H
