# The virtual board

`vboard.h` is a board for code that runs on a host: the CPU, the memory regions and the DMA controllers of one part, one periodic interrupt and one clock that never stops, around the bank model in `bank.h`. Channels keep running between windows, so a block can be in flight when a window opens. Everything it reports is `SIMULATED`.

## Run runtime code on it

The library asks for a cycle counter and a table of memory regions, and `include/qos/port.h` declares both. The virtual board implements that header with its own clock and the regions of the part it was opened with, so code that includes only `qos/` headers and the C library compiles unchanged. `tools/check-layering.sh` holds `runtime/` and `bench/kernels/` to that. Put this in `my_check.c`:

```c
#include "qos/port.h"
#include "vboard.h"

#include <stdio.h>

static unsigned s_blocks;
static void on_block(uint8_t id) { (void)id; s_blocks++; }

int main(void)
{
    // a seed, the stack in SRAM2, the buffer in SRAM1, and an interrupt of 235 cycles every millisecond.
    const vb_config_t config = { vb_part_named("stm32u585"), 1u, { [BANK_STACK] = 0x20030000u, [BANK_BUFFER] = 0x20010000u }, 160000u, 235u };
    // 256 bytes every 3,200 cycles inside SRAM1, with the descriptors in SRAM4.
    const vb_channel_t channel = { 0x20018000u, 0x20018100u, 0x28003000u, 256u, 0u, 3200u, 4u, 8u };
    if (!vb_open(&config) || !vb_channel_set(12u, &channel) || !vb_on_block(12u, on_block, 30u)) { return 1; }

    const uint32_t start = qos_cyc_now();
    if (!vb_run(&(bank_program_t){ bank_read_loop, BANK_READ_LOOP_LENGTH, 1024u, 2u })) { return 1; }
    printf("SIMULATED window of %u cycles, %u blocks\n", (unsigned)qos_cyc_delta(start, qos_cyc_now()), s_blocks);
    vb_sleep(3000000u);
    return 0;
}
```

Build it from the repository root, with the runtime file under test added to the list:

```sh
cc -std=c11 -Iinclude -Iplatform/host my_check.c platform/host/*.c platform/host/parts/*.c -o my_check
```

`tools/laxity-sim/probe_test.c` is the larger example. It runs `runtime/telemetry.c` in a loop shaped like the firmware's, with a monitor beside it, on whichever part it is given, and then in an arrangement shaped like an application. A program of its own is an array of `bank_instr_t`. `bank_recording_load` reads one that [record.py](../../tools/laxity-sim/README.md) recorded from compiled code, and `bank_synthetic` generates pseudo-random ones.

A channel's source or destination can be a peripheral, which is any address from 0x40000000 to 0x5FFFFFFF, and `request_bytes` says how much of the block one trigger releases. `vb_truth` counts the triggers and requests that were lost. The port's cycle to a peripheral is taken as one, which is a simplification: the bus behind it can take longer and hold the port.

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
| a source that `record.py` lists, or the recorder | record the programs again, then `./tools/testbed.sh` |
| a part file or its profile | `./tools/host-tests/run.sh`, `./tools/check-layering.sh` and `./tools/testbed.sh` |
| a host tool that reads or writes the port | `./tools/testbed.sh` and `cargo test --workspace` |

## Add a part

A part is three edits: `parts/ID.c`, `profiles/ID.toml` with the same id, and its name in `parts/parts.c`. No code and no check names it anywhere else. `parts/stm32h563.c` is the shortest one with two DMA controllers.

Every number in the part file has a comment that names its source:

| Fact | Where it has to come from |
| --- | --- |
| base and size of each region | the vendor's device header, by file and line |
| clock | the vendor's document or code for this part, or a comment that says it is another part's |
| DMA controllers, their channels and the FIFO of each channel | the reference manual or the application note of the DMA |
| write latency and the two arbitration rules | captures on this part. Without them they are borrowed, and `.borrowed` says so in every report |
| `.captures` | the file with the recorded points, or nothing |

The regions are numbered from 1 in the order of the table, and region `n` is bank `n` of the model. A second controller's channels start at 16. The profile holds facts and no coefficient, and a part without captures gets no characterisation file, so `laxity audit` refuses to price a placement on it.

These checks run without a capture:

- `part_test.c` runs 6,000 random cases on every part. Renaming the banks changes no window, traffic never makes one shorter, a bank nobody else uses costs nothing, every transaction that was read is written once, and the CPU loses at most two cycles for each access the DMA makes to a bank the program uses.
- `probe_test.c` runs the telemetry code, a monitor and an arrangement shaped like an application on every part.
- `tools/host-tests/test_parts.py` compares the part file with the profile.

They show that the model is consistent on the part, and not that it is right about it. `./tools/testbed.sh` prints `UNMEASURED` for such a part. On the STM32U585 the model without the kept grant, a rule that no document of ST we have states, misses the recorded points by 42.6 percent at the median, so documents alone do not make a model of a part. AN5593 describes a round robin with a quantum of one AHB transfer, in which the bus changes hands on every transfer when another master waits. Our rule differs from that: a CPU that was served and asks again in the next cycle keeps the bank while a DMA port waits.

A first campaign that lets the exam run on a new part has to contain:

1. Quiet windows of the read loop, with every channel off, at two footprints and two pass counts, and the null probe.
2. The read loop with one channel, with the data in the bank of the stack alone, of the buffer alone, of both and of neither, at five trigger rates and with no trigger.
3. The descriptor page alone in each of those banks, while the data is in a bank of its own. A part with three banks cannot separate the stack, the buffer, the data and the descriptor page, so there two of them share a bank in every point and the points have to vary which two.
4. Blocks of at least two lengths and transactions of at least two widths, so that a rule can be told from a constant.
5. A second channel with a short FIFO and no trigger, which is what the write latency was chosen on.
6. On a part with two controllers, one channel on each of them in one bank, which no capture of the STM32U585 can show.

Points that a rule was chosen on have to be kept apart from the points it is then tested on.

### What a part file cannot say

A part that needs one of these is refused and not approximated. It gets no file until the model has the mechanism and a test for it.

1. Banks that interleave by address. The RP2350 stripes the range from `SRAM_STRIPED_BASE` to `SRAM_STRIPED_END` in its `addressmap.h` over several banks.
2. More than one CPU, and priorities between masters. The RP2350 has both, the second by `BUS_PRIORITY` in its `busctrl.h`.
3. A DMA whose channels share one FIFO, as `FIFO_LEVELS` in the RP2350's `dma.h` shows.
4. A data cache or tightly coupled memory in front of the banks. The STM32H743 has both, by `__DCACHE_PRESENT` and `D1_DTCMRAM_BASE` in its `stm32h743xx.h`.
5. Wait states of the flash and misses of the instruction cache. The STM32U585 has both. The recorded read loop comes within 77 cycles of the board without them, and no longer program was compared, so what they cost one is unknown.

A later firmware port has one trap. SRAM5 has the number 5 in the profile of the STM32U5A5, while this firmware uses 5 and 6 as labels, for `QOS_REGION_SRAM1_CONTROL` and `QOS_REGION_SRAM2_ALT`.

## What the commands rest on

None of the commands replaces a capture on the board. What they rest on is in [tools/laxity-sim/README.md](../../tools/laxity-sim/README.md).
