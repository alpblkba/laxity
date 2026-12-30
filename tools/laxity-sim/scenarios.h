#ifndef LAXITY_SIM_SCENARIOS_H
#define LAXITY_SIM_SCENARIOS_H

#include "bank.h"
#include "qos/telemetry.h"

#include <stdbool.h>
#include <stdint.h>

/* return one static placement table used by the checked-in scenarios. */
const qos_placement_t *laxity_sim_placements(const char *name, uint8_t *count);

// the requester of one sweep point, with the sweep in the order of the firmware's table and the point counted from 1. returns false for a point the sweep does not have.
bool laxity_sim_sweep_point(uint32_t sweep, uint32_t point, bank_requester_t *requester);

#endif /* LAXITY_SIM_SCENARIOS_H */
