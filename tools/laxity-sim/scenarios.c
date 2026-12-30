#include "scenarios.h"

#include <string.h>

/* these values are the five placement labels carried by the measured contention capture. */
static const qos_placement_t stm32u585[] = {
    { 1u, 0u,                      1000u, 0x20002000u, 2944u, "SRAM1"  },
    { 2u, 0u,                      1000u, 0x20030000u, 2944u, "SRAM2"  },
    { 3u, 0u,                      1000u, 0x20040000u, 2944u, "SRAM3"  },
    { 6u, QOS_PLACEMENT_ALT_ADDR, 1000u, 0x20039000u, 2944u, "SRAM2b" },
    { 5u, QOS_PLACEMENT_CONTROL,  1000u, 0x20002000u, 2944u, "SRAM1c" },
};

/* this synthetic table changes one placement address and label. it represents a metadata change, not a newly measured topology. */
static const qos_placement_t stm32u585_changed[] = {
    { 1u, 0u,                      1000u, 0x20002000u, 2944u, "SRAM1"  },
    { 2u, 0u,                      1000u, 0x20030000u, 2944u, "SRAM2"  },
    { 3u, 0u,                      1000u, 0x20040000u, 2944u, "SRAM3"  },
    { 6u, QOS_PLACEMENT_ALT_ADDR, 1000u, 0x2003A000u, 2944u, "SRAM2c" },
    { 5u, QOS_PLACEMENT_CONTROL,  1000u, 0x20002000u, 2944u, "SRAM1c" },
};

const qos_placement_t *laxity_sim_placements(const char *name, uint8_t *count)
{
    if (name == NULL || count == NULL) {
        return NULL;
    }
    if (strcmp(name, "stm32u585") == 0) {
        *count = (uint8_t)(sizeof stm32u585 / sizeof stm32u585[0]);
        return stm32u585;
    }
    if (strcmp(name, "stm32u585-changed") == 0) {
        *count = (uint8_t)(sizeof stm32u585_changed / sizeof stm32u585_changed[0]);
        return stm32u585_changed;
    }
    return NULL;
}

#define LAXITY_SWEEPS    8u
#define SWEEP_MAX_POINTS 6u
#define SWEEP_CLOCK_HZ   160000000u
#define QOS_STRESS_TRIGGER_ARMED 0xFFFFFFFFu

// a copy of the firmware's table in the firmware's own syntax, so that tools/host-tests/test_bank_scenario.py reads both with one parser and fails when they differ. each point is channels, bytes per transaction, bytes per block, stride and trigger rate.
static const struct {
  const char *name;
  uint8_t points;
  struct { uint8_t channels; uint8_t width; uint32_t block_bytes; uint32_t stride; uint32_t trigger_hz; } pt[SWEEP_MAX_POINTS];
} laxity_sweeps[LAXITY_SWEEPS] = {
  { "bw", 5, {
      { 1u, 4u, 256u, 0u,  50000u },
      { 1u, 4u, 256u, 0u, 100000u },
      { 1u, 4u, 256u, 0u, 200000u },
      { 1u, 4u, 256u, 0u, 400000u },
      { 1u, 4u, 256u, 0u, 800000u },
  } },
  { "xact", 3, {
      { 1u, 4u, 256u, 0u, 200000u },
      { 1u, 2u, 256u, 0u, 200000u },
      { 1u, 1u, 256u, 0u, 200000u },
  } },
  { "chan", 3, {
      { 1u, 4u, 512u, 0u, 200000u },
      { 2u, 4u, 256u, 0u, 200000u },
      { 4u, 4u, 128u, 0u, 200000u },
  } },
  { "stride", 6, {
      { 1u, 4u, 256u,   0u, 200000u },
      { 1u, 4u, 256u,   4u, 200000u },
      { 1u, 4u, 256u,  12u, 200000u },
      { 1u, 4u, 256u,  28u, 200000u },
      { 1u, 4u, 256u,  60u, 200000u },
      { 1u, 4u, 256u, 124u, 200000u },
  } },
  { "sat", 5, {
      { 1u, 2u, 256u, 0u, 800000u },
      { 1u, 1u, 256u, 0u, 800000u },
      { 1u, 4u, 256u, 0u, 0u },
      { 1u, 1u, 256u, 0u, 0u },
      { 1u, 4u, 256u, 0u, QOS_STRESS_TRIGGER_ARMED },
  } },
  { "low", 4, {
      { 1u, 4u, 256u, 0u,  6250u },
      { 1u, 4u, 256u, 0u, 12500u },
      { 1u, 4u, 256u, 0u, 25000u },
      { 1u, 4u, 256u, 0u, 50000u },
  } },
  { "dmat", 4, {
      { 1u, 4u, 4096u, 0u, 0u },
      { 1u, 2u, 4096u, 0u, 0u },
      { 1u, 1u, 4096u, 0u, 0u },
      { 1u, 4u, 2048u, 0u, 0u },
  } },
  { "none", 0, { { 0u, 0u, 0u, 0u, 0u } } },
};

bool laxity_sim_sweep_point(uint32_t sweep, uint32_t point, bank_requester_t *requester)
{
    if (sweep >= LAXITY_SWEEPS || point < 1u || point > laxity_sweeps[sweep].points) {
        return false;
    }
    const uint32_t hz = laxity_sweeps[sweep].pt[point - 1u].trigger_hz;
    requester->channels = laxity_sweeps[sweep].pt[point - 1u].channels;
    requester->xacts_per_block = laxity_sweeps[sweep].pt[point - 1u].block_bytes /
                                 laxity_sweeps[sweep].pt[point - 1u].width;
    requester->period_cyc = hz == QOS_STRESS_TRIGGER_ARMED ? BANK_ARMED : hz == 0u ? 0u : SWEEP_CLOCK_HZ / hz;
    return true;
}
