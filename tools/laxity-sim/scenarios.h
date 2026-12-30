// this describes one firmware, the one in firmware/stm32u585, and is not meant to describe another.
#ifndef LAXITY_SIM_SCENARIOS_H
#define LAXITY_SIM_SCENARIOS_H

#include "part.h"
#include "qos/telemetry.h"

#include <stdbool.h>
#include <stdint.h>

/* return one static placement table used by the checked-in scenarios. */
const qos_placement_t *laxity_sim_placements(const char *name, uint8_t *count);

// the part this firmware runs on.
#define LAXITY_SIM_PART            "stm32u585"
// GPDMA1 channels 12 to 15, which run the sweeps.
#define LAXITY_SIM_STRESS_CHANNEL  12u
#define LAXITY_SIM_STRESS_CHANNELS 4u
#define LAXITY_SIM_CLOCK_HZ        160000000u

// its periodic interrupt, one every millisecond that costs about 235 cycles, read off the capture 20260919T223949Z-stress-fn-c1-v1-s1, whose quiet windows fall into two groups that far apart.
#define LAXITY_SIM_TICK_PERIOD_CYC 160000u
#define LAXITY_SIM_TICK_COST_CYC   235u

#define LAXITY_SWEEPS            8u
#define SWEEP_MAX_POINTS         6u
#define QOS_STRESS_TRIGGER_ARMED 0xFFFFFFFFu

// a copy of the firmware's sweeps, with every point as channels, bytes per transaction, bytes per block, stride and trigger rate.
typedef struct {
    const char *name;
    uint8_t points;
    struct { uint8_t channels; uint8_t width; uint32_t block_bytes; uint32_t stride; uint32_t trigger_hz; } pt[SWEEP_MAX_POINTS];
} laxity_sim_sweep_t;
extern const laxity_sim_sweep_t laxity_sweeps[LAXITY_SWEEPS];

// what one sweep point asks of every channel it runs, with the sweep in the order of the firmware's table and the point counted from 1. the regions are the caller's to fill in. returns the number of channels, or 0 for a point the sweep does not have.
uint32_t laxity_sim_sweep_point(uint32_t sweep, uint32_t point, bank_channel_t *channel);

#endif /* LAXITY_SIM_SCENARIOS_H */
