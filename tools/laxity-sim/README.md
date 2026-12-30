# Working without the board

The programs in this directory stand in for the STM32U585: a cycle-level model of its SRAM banks and GPDMA1, a virtual board around that model, a serial port that behaves like the board's, and a simulator of telemetry streams. One command runs their checks and prints what they can answer:

```sh
./tools/testbed.sh
```

Its last part is the list this file is about. Each line names its evidence, and its figures are read out of the run that just finished, so the list and not this file is the place to look up a number. A line whose check did not run says `NOT_RUN` with the reason. Logs stay in `build/testbed/`.

Every window and cost produced here is `SIMULATED` and stays out of `profiles/` and `results/raw/`.

## What it can answer

The evidence is one of three kinds, and they do not carry the same weight.

| Question | Program | Evidence |
| --- | --- | --- |
| What DMA data costs the read loop when it shares a bank with the loop's stack or buffer | `exam.py` | recorded captures |
| What a second channel adds in the same bank | `exam.py` | recorded captures |
| How often a window misses the periodic interrupt | `vboard_test.c` | a recorded capture |
| What the descriptor page alone costs a victim that accesses memory about as often as the inference | `exam.py` | a synthetic stream, compared with captures |
| What restarting the trigger timer does to the spread of the windows | `vboard_test.c` | a synthetic stream |
| Whether runtime code notices a fault on the board | `probe_test.c` | the model's word alone |
| Whether the audit's high end holds at the points it was derived from | `closed_loop.py` | the model's word alone |
| Whether `laxity console` and the viewer work against a port | `virtual_board_test.py` | the model's word alone |

One arbitration rule was chosen with all the recorded points of one channel in view, and the write latency of the DMA was chosen on one of the twelve points with two channels. The figures on those points describe a fit. The other eleven points with two channels took part in no choice.

## What it cannot answer

The inference is not modelled, because its access sequence is under ST's licence. The synthetic streams are pseudo-random, are tuned to two of its measured costs at one rate, and stand for nothing else about it.

The descriptor page beside the read loop is a known limit: the model is much further off there than for data. Traffic in a bank the victim does not use costs a few cycles on the board and none in the model.

`closed_loop.py` also asks the audit about rates between the sweep points, blocks of 1 to 256 transactions, and two channels in one bank. Some of these cost more than the high end the audit prints. They are listed in `KNOWN_ABOVE` in that file by overlap, channels, block length and rate band, with the worst ratio, and a case that is not on the list fails the check. No capture has a block shorter than 32 transactions, so what the table says about shorter ones is the model's word alone.

`probe_test.c` lists one fault it cannot see. When a channel at 800 kHz shares a bank with the stack it already loses triggers, so a doubled rate moves the same blocks.

## The virtual board's serial port

`virtual_board` opens a pseudo terminal, prints its path, and answers there until it is stopped:

```sh
./tools/laxity-sim/build.sh
./build/laxity-sim/virtual_board
```

In another terminal, with the path it printed:

```sh
LAXITY_PORT=/dev/ttys004 laxity console roXa
LAXITY_PORT=/dev/ttys004 laxity tui --serial
```

It sends framed telemetry from `runtime/telemetry.c` at 50 passes per second and the firmware's status lines once a second. It honours the keys for the read loop, the sweeps, the regions of the data, the buffer, the stack and the descriptor page, the footprints, the load counts and the held second channel. The held channel has no buffers in SRAM4, so `M` and `d` exclude each other. Any other key changes nothing, and `laxity console` reports it as not confirmed. The header frame marks the stream as simulated, and the `infer` line carries no verdict. `tools/stm32/capture.sh` refuses a pseudo terminal, so such a stream cannot become a capture.

The model prices a bank and not an address, so a stride or a footprint changes which registers would be written and how many loads run, and nothing else.

## Telemetry scenarios

`laxity-sim` runs the production `runtime/telemetry.c` ring, sequence numbering, header generation, framing and CRC on a host. Only the record producer is synthetic. Most actions replay checked-in telemetry patterns for host development, and the `bank` action computes its windows with the bank model.

Build and stream a scenario from the repository root:

```sh
./tools/laxity-sim/build.sh
./build/laxity-sim/laxity-sim \
    --scenario sram3-asymmetry \
    --seed 1 \
    --udp 127.0.0.1:50505
```

Use `--output PATH` instead of UDP, or use both destinations together. An output path must not exist, since the simulator never overwrites a capture. A scenario name resolves to `scenarios/NAME.lxs`; an explicit path reads that file instead.

The STM32-derived scenarios use the medians in `RESULTS.md`. Their constant samples preserve those measured values without presenting a synthetic distribution as measured data. The `jitter` field is available for deterministic visual testing, and the same scenario plus seed produces identical bytes.

### Scenario format

Header fields have a fixed order so malformed scenarios fail before their first action:

```text
schema 1
name example
clock 160000000 159999900
period_cycles 3200000
pace_ms 20
header_flags 1
null_probe 14 14 118 118 128
placements stm32u585
```

Actions use decimal integers:

```text
emit COUNT PLACEMENT TARGET FOOTPRINT EXEC_CYC JITTER BATCH
overflow COUNT PLACEMENT TARGET FOOTPRINT EXEC_CYC JITTER
set_release CYCLE
crc_next
gap_next
silence MILLISECONDS
placements PLACEMENT_SET
bank COUNT BUFFER STACK TARGET DESCRIPTORS SWEEP POINT
```

`TARGET` is the region id packed into the low byte of `aggressor_idx`, the region the aggressor's buffers sit in, with zero meaning no aggressor. `FOOTPRINT` is the high byte. The firmware fills that byte with a footprint index or a sweep point depending on the run, so the viewer shows it as an index and the scenario value reaches it unchanged. The simulator runs the production writer, so its stream carries the wire version in `include/qos/telemetry.h`, currently 3.

`overflow` fills the real 32-record telemetry ring before draining it, so target-drop accounting comes from production code. `crc_next` corrupts the next batch after production framing. `gap_next` discards one complete drain after sequence numbers have advanced, which represents transport loss rather than a target drop. `silence` delays only live UDP output because a byte file cannot encode idle time.

`bank` emits `COUNT` records whose windows the bank model computes. `BUFFER`, `STACK`, `TARGET` and `DESCRIPTORS` are region ids from 1 to 4, `SWEEP` is the position of a sweep in the firmware's table, counted from 0, and `POINT` is the point in it. Point 0 means no traffic and goes with `TARGET` 0. Each record starts at a phase of the trigger drawn from the seed. `scenarios/read-loop-banks.lxs` uses it for three placements over the bandwidth sweep.

`pace_ms` delays each UDP datagram. File-only generation has no artificial delay.

## Checks

`tools/laxity-sim/test.sh` builds the simulator with the production telemetry implementation, parses every checked-in scenario with `tools/telemetry_parse.py`, verifies cell medians, exercises CRC, gap, drop, wrap and metadata behaviour, compares file and UDP bytes, and proves seeded jitter is deterministic. It also runs the bank model's unit tests and the exam.

[platform/host/README.md](../../platform/host/README.md) says which command a change has to pass.
