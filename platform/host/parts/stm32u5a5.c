// the STM32U5A5, a sibling of the STM32U585 with more memory and the same DMA. nothing was recorded on it.
#include "part.h"

// bases and sizes from ST's stm32u5a5xx.h in cmsis-device-u5, lines 1778 to 1782 and 1757 to 1761. the domains are from stm32u5xx_ll_pwr.h, which is one file for the family.
static const qos_mem_region_t s_regions[] = {
    { 1u, "SRAM1", 0x20000000u, 0x000C0000u, "main", "", 1000u, 0u },
    { 2u, "SRAM2", 0x200C0000u, 0x00010000u, "main", "", 1000u, 0u },
    { 3u, "SRAM3", 0x200D0000u, 0x000D0000u, "main", "", 1000u, 0u },
    { 4u, "SRAM4", 0x28000000u, 0x00004000u, "SmartRun", "", 1000u, 0u },
    { 5u, "SRAM5", 0x201A0000u, 0x000D0000u, "main", "", 1000u, 0u },
};

const vb_part_t vb_stm32u5a5 = {
    .id = "stm32u5a5",
    // the clock of its family. no source for this part was read.
    .clock_hz = 160000000u,
    .regions = s_regions,
    .bank = {
        .banks = sizeof s_regions / sizeof s_regions[0],
        .controllers = 1u,
        // GPDMA1, whose 16 channels stm32u5a5xx.h lists. the FIFO sizes are AN5593's, tables 2 and 3, which were not opened when this file was written.
        .controller = { { 16u, { 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 32u, 32u, 32u, 32u } } },
        // the STM32U585's.
        .write_latency_cyc = 4u,
    },
    .borrowed = "the clock is its family's, and the write latency and both arbitration rules are the STM32U585's",
};
