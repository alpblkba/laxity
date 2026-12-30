# Working without the board

The programs in this directory stand in for a board: a cycle-level model of a part's SRAM banks and DMA controllers, a virtual board around that model, programs recorded from compiled code, a serial port that behaves like the STM32U585 board's, and a simulator of telemetry streams. The parts are files under `platform/host/parts/`, and [platform/host/README.md](../../platform/host/README.md) says how to add one. One command runs their checks and prints what they can answer:

```sh
./tools/testbed.sh
```

Its last part is the list this file is about, followed by what stands behind each part. Only the STM32U585 has captures. Each line names its evidence, and its figures are read out of the run that just finished, so the list and not this file is the place to look up a number. A line whose check did not run says `NOT_RUN` with the reason. Logs stay in `build/testbed/`.

Every window and cost produced here is `SIMULATED` and stays out of `profiles/` and `results/raw/`.

## What it can answer

The evidence is one of three kinds, and they do not carry the same weight.

| Question | Program | Evidence |
| --- | --- | --- |
| What DMA data costs the read loop when it shares a bank with the loop's stack or buffer | `exam.py` | recorded captures |
| What a second channel adds in the same bank | `exam.py` | recorded captures |
| How long a window of the read loop is beside one channel | `exam.py` | recorded captures |
| Whether a program recorded from compiled code takes the cycles the board took | `record_test.py` | recorded captures |
| How often a window misses the periodic interrupt | `vboard_test.c` | a recorded capture |
| What the descriptor page alone costs a victim that accesses memory about as often as the inference | `exam.py` | a synthetic stream, compared with captures |
| What restarting the trigger timer does to the spread of the windows | `vboard_test.c` | a synthetic stream |
| Whether runtime code notices a fault on the board | `probe_test.c` | the model's word alone |
| What a peripheral that moves one word per request costs | `part_test.c` | the model's word alone |
| What one push into the telemetry ring costs, alone and beside traffic | `probe_test.c` | the model's word alone |
| Whether the audit's high end holds at the points it was derived from | `closed_loop.py` | the model's word alone |
| Whether `laxity console` and the viewer work against a port | `virtual_board_test.py` | the model's word alone |

One arbitration rule was chosen with all the recorded points of one channel in view, and the write latency of the DMA was chosen on one of the twelve points with two channels. The figures on those points describe a fit. The other eleven points with two channels took part in no choice.

## What it cannot answer

The inference is not modelled, because its access sequence is under ST's licence. The synthetic streams are pseudo-random, are tuned to two of its measured costs at one rate, and stand for nothing else about it.

The descriptor page beside the read loop is a known limit. The model is up to 34 percent off there, as a share of a cost of a few cycles per block. As a share of the window the worst error is 1.2 percent over all 226 points with one channel swept, and 0.40 percent where only the descriptor page is shared, so the model says how long such a window is and not what one block of it costs. Traffic in a bank the victim does not use costs a few cycles on the board and none in the model.

`closed_loop.py` also asks the audit about rates between the sweep points, blocks of 1 to 256 transactions, and two channels in one bank. Some of these cost more than the high end the audit prints. They are listed in `KNOWN_ABOVE` in that file by overlap, channels, block length and rate band, with the worst ratio, and a case that is not on the list fails the check. No capture has a block shorter than 32 transactions, so what the table says about shorter ones is the model's word alone.

`probe_test.c` lists one fault it cannot see. When a channel at 800 kHz shares a bank with the stack it already loses triggers, so a doubled rate moves the same blocks.

## Programs recorded from compiled code

`record.py` compiles named sources with the flags of the firmware, runs one function in an emulated Cortex-M33, and writes every instruction into a file under `programs/`. The file carries the hash of each source, the compiler, the flags and the objects the function accesses. It never opens the firmware's ELF and refuses a source under `backend/`.

Only the recorder needs the emulator and the disassembler, in a virtual environment outside the repository:

```sh
python3 -m venv ~/.venvs/laxity-record
~/.venvs/laxity-record/bin/pip install unicorn==2.1.4 capstone==5.0.9
~/.venvs/laxity-record/bin/python tools/laxity-sim/record.py
```

Unicorn's repository carries the GPL, version 2, while its PyPI page says BSD, so nothing of it is vendored here and nothing but the recorder imports it. `record_test.py` records everything again and compares. It says `NOT_RUN` without the packages or the compiler, and `LAXITY_RECORD_PYTHON` names another Python that has them. After an edit to a recorded source, run `record.py` again, since that test compares the hashes with or without the packages.

| Cycles alone | Board | Recorded |
| --- | --- | --- |
| read loop, 1,024 words, 4 passes | 53,912 | 53,865 |
| read loop, 1,024 words, 8 passes | 107,741 | 107,701 |
| read loop, 16,384 words, 1 pass | 215,165 | 215,088 |
| read loop, 32,768 words, 1 pass | 430,192 | 430,128 |
| null probe, two reads of the counter | 14 | 14 |
| null probe, one push into the ring | 118 | 123 |

The last two figures of the read loop on the board are the recorded medians less one and three periodic interrupts of 235 cycles. The push is five cycles too long, and this is how well the testbed knows the cost of a library function. The timing rules charge one cycle for each register that an instruction loads or stores, and what the core does with several registers in one instruction is not in them.

A recorded program is added in `RECORDINGS` in `record.py`, with its sources, its arguments and the address ranges of its objects.

## The virtual board's serial port

This program describes the firmware in `firmware/stm32u585` on the STM32U585, as `scenarios.c` does, and no other part or firmware. `virtual_board` opens a pseudo terminal, prints its path, and answers there until it is stopped:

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

`tools/laxity-sim/test.sh` builds the simulator with the production telemetry implementation, parses every checked-in scenario with `tools/telemetry_parse.py`, verifies cell medians, exercises CRC, gap, drop, wrap and metadata behaviour, compares file and UDP bytes, and proves seeded jitter is deterministic. It also runs the bank model's unit tests on every part, the recorded programs and the exam.

[platform/host/README.md](../../platform/host/README.md) says which command a change has to pass.
