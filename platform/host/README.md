# The virtual board

`vboard.h` is a board for code that runs on a host: one CPU, one GPDMA1, one periodic interrupt and one clock that never stops, around the bank model in `bank.h`. Channels keep running between windows, so a block can be in flight when a window opens. Everything it reports is `SIMULATED`.

## Run runtime code on it

`qos_cyc_now`, `qos_cyc_delta` and `qos_cyc_wrapped` keep their declarations in `platform/cortex-m33/counters_dwt.h` and read the board's clock, so code that includes that header compiles unchanged. Put this in `my_check.c`:

```c
#include "counters_dwt.h"
#include "vboard.h"

#include <stdio.h>

static unsigned s_blocks;
static void on_block(uint8_t id) { (void)id; s_blocks++; }

int main(void)
{
    const vb_config_t config = { 1u, { [BANK_STACK] = 0x20030000u, [BANK_BUFFER] = 0x20010000u }, VB_TICK_PERIOD_CYC, VB_TICK_COST_CYC };
    // 256 bytes every 3,200 cycles inside SRAM1, with the descriptors in SRAM4.
    const vb_channel_t channel = { 0x20018000u, 0x20018100u, 0x28003000u, 256u, 3200u, 4u, 8u };
    if (!vb_open(&config) || !vb_channel_set(12u, &channel) || !vb_on_block(12u, on_block, 30u)) { return 1; }

    const uint32_t start = qos_cyc_now();
    if (!vb_run(&(bank_program_t){ bank_read_loop, BANK_READ_LOOP_LENGTH, 1024u })) { return 1; }
    printf("SIMULATED window of %u cycles, %u blocks\n", (unsigned)qos_cyc_delta(start, qos_cyc_now()), s_blocks);
    vb_sleep(3000000u);
    return 0;
}
```

Build it from the repository root, with the runtime file under test added to the list:

```sh
cc -std=c11 -Iinclude -Iplatform/host -Iplatform/cortex-m33 -Iplatform/stm32u5 \
   my_check.c platform/host/vboard.c platform/host/bank.c platform/host/bank_read_loop.c \
   platform/stm32u5/memory_map.c -o my_check
```

`tools/laxity-sim/probe_test.c` is the larger example. It runs `runtime/telemetry.c` in a loop shaped like the firmware's, with a monitor beside it. A program of its own is an array of `bank_instr_t`, and `bank_synthetic` in `bank_synthetic.c` generates pseudo-random ones.

## Switch a fault on

`vb_fault_set(kind, target, first_window)` starts one fault at that window, and `VB_FAULT_NONE` takes it away:

| Kind | Target | What happens |
| --- | --- | --- |
| `VB_FAULT_OBJECT_MOVED` | an object | it turns up in the next bank |
| `VB_FAULT_CHANNEL_FAST` | a channel | it runs at twice the rate it is set to |
| `VB_FAULT_CHANNEL_SILENT` | a channel | its triggers stop |
| `VB_FAULT_PROGRAM_LONG` | 0 | the program runs a tenth more iterations |
| `VB_FAULT_LINK_DOWN` | 0 | `vb_link_ready` returns false, so a loop that honours it fills the ring and drops a record |

`vb_truth` says what really happened in the last window, the active fault included. Code under test has no such thing on a real board, so only the test reads it.

## Which command a change has to pass

| Change | Command |
| --- | --- |
| a file under `runtime/` | `./tools/testbed.sh` and `./tools/host-tests/run.sh` |
| the audit's cost model, the rounding of the ranges, or the bank model | `./tools/testbed.sh`, and `./tools/laxity-sim/test.sh` for the bank model |
| a host tool that reads or writes the port | `./tools/testbed.sh` and `cargo test --workspace` |

None of them replaces a capture on the board. What they rest on is in [tools/laxity-sim/README.md](../../tools/laxity-sim/README.md).
