# Virtual target

`laxity-sim` runs the production `runtime/telemetry.c` ring, sequence numbering, header generation, framing and CRC on a host. Only the record producer is synthetic. Most actions replay checked-in telemetry patterns for host development. The `bank` action instead computes its windows with a cycle-level model of one bank arbiter, one DMA requester and the firmware's read loop.

`exam.py` compares that model with the 226 recorded read loop points that carry traffic. On the 122 whose data shares a bank with the loop's stack or buffer, the error of the added cycles is 1.4% at the median, 3.7% at the 90th percentile and 12.2% at worst. One of the arbitration rules was chosen with all of these points in view, so the figures describe a fit to the recorded points rather than a prediction for others.

The model does not cover the inference, whose access sequence is under ST's licence, or a second requester. The descriptor term is a known limit: on the 66 points where only the descriptor page shares a bank, the error is 9.3% at the median and 34.1% at worst, and for a victim that rarely accesses that bank it reaches 28.9%. Where nothing shares a bank the board still measures 2 to 67 cycles and the model gives none. Every window and cost it produces is `SIMULATED` and stays out of `profiles/` and `results/raw/`.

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

## Scenario format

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

Run the host-only checks without an STM32 SDK or board:

```sh
./tools/laxity-sim/test.sh
```

The checks compile the production telemetry implementation into the simulator, parse every checked-in scenario with `tools/telemetry_parse.py`, verify measured cell medians, exercise CRC, gap, drop, wrap and metadata behaviour, compare file and UDP bytes, and prove seeded jitter is deterministic. They also run the bank model's unit tests and the exam.

A change to the cost model, meaning the audit's pricing, the rounding of coefficient ranges or the bank model itself, has to pass the closed loop:

```sh
python3 tools/laxity-sim/closed_loop.py
```

It derives a coefficient range from the model, writes a project with it, runs `laxity audit` on 135 placements and rates, and fails when a placement's simulated cost is above the high end the audit prints. `tools/host-tests/run.sh` runs it too.
