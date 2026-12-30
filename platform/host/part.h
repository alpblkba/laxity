// a part as the testbed knows it: one constant structure per part in parts/, which parts/parts.c lists.
#ifndef LAXITY_PART_H
#define LAXITY_PART_H

#include "bank.h"
#include "qos/port.h"

#include <stdint.h>

typedef struct {
    const char *id;                     // the name of its file under profiles/
    uint32_t clock_hz;
    const qos_mem_region_t *regions;    // numbered from 1 in this order, and region n is bank n of the model. activation_target is 0 where nobody chose a placement yet
    bank_part_t bank;
    const char *captures;               // what was recorded on this part, or NULL
    const char *borrowed;               // the facts in this file that come from another part and are unverified here, or NULL
} vb_part_t;

extern const vb_part_t *const vb_parts[];
extern const uint32_t vb_part_count;

// the part with this id, or NULL.
const vb_part_t *vb_part_named(const char *id);

#endif
