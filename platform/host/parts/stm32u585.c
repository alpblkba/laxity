// the STM32U585, the part the captures were recorded on.
#include "part.h"

// bases and sizes from ST's stm32u585xx.h, lines 1727 to 1730 and 1708 to 1711, and the domains from stm32u5xx_ll_pwr.h, line 416, as in platform/stm32u5/memory_map.c. tools/host-tests/test_parts.py compares the two and the profile.
static const qos_mem_region_t s_regions[] = {
    { 1u, "SRAM1", 0x20000000u, 0x00030000u, "main", "", 1000u, 1u },
    { 2u, "SRAM2", 0x20030000u, 0x00010000u, "main", "", 1000u, 1u },
    { 3u, "SRAM3", 0x20040000u, 0x00080000u, "main", "", 1000u, 1u },
    { 4u, "SRAM4", 0x28000000u, 0x00004000u, "SmartRun", "", 1000u, 0u },
};

const vb_part_t vb_stm32u585 = {
    .id = "stm32u585",
    // the .ioc of firmware/stm32u585, and the counter runs at that rate on the board, as every header frame of a capture says.
    .clock_hz = 160000000u,
    .regions = s_regions,
    .bank = {
        .banks = sizeof s_regions / sizeof s_regions[0],
        .controllers = 1u,
        // GPDMA1. AN5593 table 3 and RM0456 table 135 give channels 0 to 11 a FIFO of 8 bytes and channels 12 to 15 one of 32 bytes.
        .controller = { { 16u, { 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 8u, 32u, 32u, 32u, 32u } } },
        // chosen on one recorded point, the read loop with its stack in SRAM3 beside a second channel with a FIFO of two words and no trigger. with 1 to 3 cycles the model adds about 41,960 cycles there and with 4 or 5 about 28,675, where the board added 28,944.
        .write_latency_cyc = 4u,
    },
    .captures = "the recorded points of the read loop in bench/sweeps/read_cells.tsv",
};
