#include "probe_monitor.h"

#include "qos/port.h"

#include <stddef.h>

static probe_declaration_t s_declared;
static uint32_t s_blocks;
static uint32_t s_blocks_at_begin;
static uint32_t s_begin_cyc;
static probe_distance_t s_distance;

void probe_declare(const probe_declaration_t *declaration) { s_declared = *declaration; }

void probe_on_block(uint8_t id)
{
    (void)id;
    s_blocks++;
}

void probe_begin(void)
{
    s_blocks_at_begin = s_blocks;
    s_begin_cyc = qos_cyc_now();
}

unsigned probe_end(const uint32_t object_address[PROBE_OBJECTS])
{
    const uint32_t length = qos_cyc_delta(s_begin_cyc, qos_cyc_now());
    const int32_t blocks = (int32_t)(s_blocks - s_blocks_at_begin);
    const int32_t due = (int32_t)(length / s_declared.period_cyc);
    unsigned failed = 0u;

    for (unsigned i = 0u; i < PROBE_OBJECTS; ++i) {
        if (s_declared.object_region[i] == 0u) { continue; }
        const qos_mem_region_t *region = qos_mem_region(s_declared.object_region[i]);
        if (region == NULL || object_address[i] - region->base >= region->size) { failed |= PROBE_OBJECT; }
    }
    // a window of due periods and a part of one holds due or due + 1 ends of blocks.
    s_distance = (probe_distance_t){ blocks - (due + 1), due - blocks, (int32_t)length - (int32_t)s_declared.longest_cyc };
    if (s_distance.blocks_above > (int32_t)s_declared.blocks_above || s_distance.blocks_below > (int32_t)s_declared.blocks_below) {
        failed |= PROBE_RATE;
    }
    if (s_distance.longer_cyc > (int32_t)s_declared.longer_cyc) { failed |= PROBE_LENGTH; }
    return failed;
}

probe_distance_t probe_distance(void) { return s_distance; }
