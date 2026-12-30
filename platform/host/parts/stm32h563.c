// the STM32H563, another family with the same DMA twice, another clock and three banks. nothing was recorded on it.
#include "part.h"

// bases and sizes from ST's stm32h563xx.h in cmsis-device-h5, lines 1733 to 1742. the clock domains are not named here, because no source for them was read. the 4 KiB of backup SRAM are left out, as on the other parts.
static const qos_mem_region_t s_regions[] = {
    { 1u, "SRAM1", 0x20000000u, 0x00040000u, "", "", 1000u, 0u },
    { 2u, "SRAM2", 0x20040000u, 0x00010000u, "", "", 1000u, 0u },
    { 3u, "SRAM3", 0x20050000u, 0x00050000u, "", "", 1000u, 0u },
};

const vb_part_t vb_stm32h563 = {
    .id = "stm32h563",
    // the highest the header comment of stm32h5xx_hal_rcc.c gives, line 142.
    .clock_hz = 250000000u,
    .regions = s_regions,
    .bank = {
        .banks = sizeof s_regions / sizeof s_regions[0],
        .controllers = 2u,
        // GPDMA1 and GPDMA2, whose 8 channels each stm32h563xx.h lists. the FIFO sizes are AN5593's, tables 2 and 3, which were not opened when this file was written.
        .controller = { { 8u, { 8u, 8u, 8u, 8u, 32u, 32u, 32u, 32u } }, { 8u, { 8u, 8u, 8u, 8u, 32u, 32u, 32u, 32u } } },
        // the STM32U585's.
        .write_latency_cyc = 4u,
    },
    .borrowed = "the write latency and both arbitration rules are the STM32U585's",
};
