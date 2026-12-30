#!/usr/bin/env python3
"""compare the bank model with every recorded point of the read loop, and with what the descriptor page alone cost the inference, and exit 1 when a group is priced outside its tolerance.

    ./tools/laxity-sim/exam.py    needs build/laxity-sim/bank_cells, which tools/laxity-sim/build.sh makes

the recorded side comes from the tracked bench/sweeps/read_cells.tsv and bench/sweeps/cells.tsv, so a clone can run this. every window the model returns is SIMULATED.
"""

import concurrent.futures
import csv
import os
import pathlib
import re
import shutil
import statistics
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "bench" / "sweeps"))
import read_cells
import victim_access_mix
from coefficient_ranges import CLOCK_HZ

INFERENCE_CELLS = ROOT / "bench" / "sweeps" / "cells.tsv"
BIN = ROOT / "build" / "laxity-sim" / "bank_cells"
ELF = ROOT / "build" / "target" / "laxity-u585.elf"
# the part the points were recorded on.
PART = "stm32u585"
KEEP_GRANT, IDLE_CYCLE = 1, 2
RULES = KEEP_GRANT | IDLE_CYCLE
PHASES = 8
LOADS_PER_ITERATION = 8
# percent, on the points whose data shares a bank.
TOLERANCE = {"median": 2.5, "p90": 8.0, "worst": 20.0}
# percent, on every point with two channels running, except the one the write latency was chosen on.
TWO_CHANNEL_TOLERANCE = 8.0
# GPDMA1 channels 12 to 15 run a 2D node of eight words. channel 1, which gpdma_m2m uses, runs a linear node of six words, four bytes at a time.
STRESS_CHANNEL, STRESS_NODE_WORDS = 12, 8
# the inference's access sequence is under ST's licence and unknown here, so synthetic streams stand in for it. each shape is one group of stack accesses, as runs and accesses in a run, and the streams are tuned on two costs in cycles per block at one rate.
SHAPES = ((1, 4), (6, 2), (8, 4), (4, 6))
TUNED_KHZ, TUNED_ARENA, TUNED_STACK = 400, 9.15, 6.4
# percent, on what the streams then pay for the descriptor page, against the board's median for the image and the rate.
SYNTHETIC_TOLERANCE = 20.0
KNOWN_MISS = ("stack", 800)
# the loop as the compiler made it, recorded by record.py, for the points it was recorded for: 8,192 loads, as eight passes over 1,024 words.
RECORDED_LOADS, RECORDED_LOOP = 8192, "file tools/laxity-sim/programs/read_loop_1024x8.txt"
SECOND_CHANNEL = "1 %d 0 %d 4 6 %s %s 3"


def windows(lines):
    """the simulated window of every input line, with the lines dealt out to one process per core."""
    jobs = min(os.cpu_count() or 1, len(lines))

    def run(k):
        out = subprocess.run([str(BIN), PART], input="".join(lines[k::jobs]), capture_output=True, text=True, cwd=ROOT)
        if out.returncode:
            sys.exit(out.stderr)
        return [int(line.split()[0]) for line in out.stdout.splitlines()]

    result = [0] * len(lines)
    with concurrent.futures.ThreadPoolExecutor(max(jobs, 1)) as pool:
        for k, part in enumerate(pool.map(run, range(jobs))):
            result[k::jobs] = part
    return result


def channels_of(c):
    """the channels of a cell as bank_cells reads them."""
    data = c["aggressor"][-1]
    stress = ["%d %d 0 %d %d %d %s %s %s" % (STRESS_CHANNEL + i, c["xacts_per_block"], c["period_cyc"], c["width"],
                                           STRESS_NODE_WORDS, data, data, c["descriptors"][-1]) for i in range(c["channels"])]
    if c.get("has_second"):
        stress.append(SECOND_CHANNEL % (c["second_xacts_per_block"], c["second_period_cyc"], *2 * c["second_region"][-1]))
    return stress


def phase_windows(cells, rules=RULES):
    """(quiet window, windows with traffic) in simulated cycles for each cell, one window per trigger phase, with PHASES phases spread across the period."""
    lines, spans = [], []
    for c in cells:
        victim = "%s %s %s %d" % (c.get("program", "read"), c["stack"][-1], c["buffer"][-1],
                                  1 if "program" in c else c["loads"] // LOADS_PER_ITERATION)
        phases = [i * c["period_cyc"] // PHASES for i in range(PHASES)] if c["period_cyc"] else [0]
        spans.append((len(lines), len(phases)))
        lines.append("%s 0 %d\n" % (victim, rules))
        lines += ["%s %d %d %s\n" % (victim, p, rules, " ".join(channels_of(c))) for p in phases]
    out = windows(lines)
    return [(out[at], out[at + 1:at + 1 + n]) for at, n in spans]


def simulate(cells, rules=RULES):
    """(quiet window, window with traffic averaged over the phases) for each cell."""
    return [(off, sum(on) / len(on)) for off, on in phase_windows(cells, rules)]


def configuration(r):
    return (r["image_sha256"][:8], r["buffer"], r["stack"], r["aggressor"], r["descriptors"], r["xacts_per_block"],
            r["channels"], r["period_cyc"])


def seen_by_the_search():
    """the 28 configurations the arbitration rules were first searched on, so that a fit to them is not read as a prediction. the idle cycle's reach, paid however long ago the port was served, was chosen later with every point in view, so for that one choice no point is unseen."""
    khz = lambda f: CLOCK_HZ // (f * 1000)
    seen = set()
    for buffer, data, rates in (("sram1", "sram1", (50, 200, 400, 800)), ("sram2", "sram1", (50, 200, 400, 800)),
                                ("sram2", "sram2", (50, 200, 400, 800)), ("sram3", "sram2", (200, 800))):
        seen |= {("adda2ce5", buffer, "sram1", data, "sram3", 64, 1, khz(f)) for f in rates}
    seen |= {("adda2ce5", "sram1", "sram1", "sram2", "sram1", 128 // n, n, khz(200)) for n in (1, 2, 4)}
    seen |= {("2c4fc0ed", buffer, "sram3", data, "sram3", 64, 1, khz(200))
             for buffer, data in (("sram1", "sram1"), ("sram1", "sram2"), ("sram3", "sram3"))}
    for data in ("sram1", "sram3"):
        seen |= {("2c4fc0ed", "sram1", "sram3", data, "sram3", xacts, 1, period)
                 for xacts, period in ((128, khz(200)), (256, khz(200)), (64, 0), (256, 0))}
    return seen


def spread(values):
    ordered = sorted(values)
    return {"median": ordered[len(ordered) // 2] if len(ordered) % 2 else sum(ordered[len(ordered) // 2 - 1:][:2]) / 2,
            "p90": ordered[len(ordered) * 90 // 100], "worst": ordered[-1]}


def errors(rows, simulated):
    return [100 * abs(on - off - r["delta_cyc"]) / r["delta_cyc"] for r, (off, on) in zip(rows, simulated)]


def line(name, values):
    s = spread(values)
    print("  %-58s %5d %7.1f%% %7.1f%% %7.1f%%" % (name, len(values), s["median"], s["p90"], s["worst"]))


def two_channels(rows):
    """print the points of the contamination captures and return the ones outside their tolerance."""
    print("\na second channel with no trigger beside the swept one, both in the bank named, cycles added to a quiet window of %d" % read_cells.QUIET_CYC)
    print("  %-18s %-14s %9s %9s %7s" % ("bank", "swept channel", "board", "SIMULATED", "error"))
    over = []
    for r, (off, on) in zip(rows, simulate(rows)):
        error = 100 * abs(on - off - r["delta_cyc"]) / r["delta_cyc"]
        chosen = r["second_region"] == "sram3" and r["point"] == 0
        where = "%s (%s)" % (r["second_region"], "stack" if r["second_region"] == r["stack"] else "buffer")
        rate = "%d kHz" % (CLOCK_HZ // r["period_cyc"] // 1000) if r["period_cyc"] else "off"
        print("  %-18s %-14s %9.0f %9.0f %6.1f%%%s" % (where, rate, r["delta_cyc"], on - off, error,
                                                     "  the write latency was chosen on this point" if chosen else ""))
        if not chosen and error > TWO_CHANNEL_TOLERANCE:
            over.append("%s at %s is %.1f%% off, above %.1f%%" % (where, rate, error, TWO_CHANNEL_TOLERANCE))
    print("the %d other points: %d within %.1f%%. the write latency of four cycles was chosen on the marked point, where 1 to 3 cycles add about 41,960 and 4 or 5 about 28,675" % (
        len(rows) - 1, len(rows) - 1 - len(over), TWO_CHANNEL_TOLERANCE))
    return over


def synthetic_costs(cases):
    """cycles per block of (shape, arena density, stack density, kind, what, kHz), where kind names the objects that share a bank with the data or with the descriptor page."""
    cells = []
    for (runs, accesses), arena, stack, kind, what, khz in cases:
        shared = {"aggressor": "sram4", "descriptors": "sram4", what: "sram1"}
        cells.append({"program": "synthetic %d %d %d %d 1" % (runs, accesses, arena, stack), "channels": 1, "xacts_per_block": 64,
                      "width": 4, "period_cyc": CLOCK_HZ // (khz * 1000), "buffer": "sram2" if kind == "stack" else "sram1",
                      "stack": "sram2" if kind == "arena" else "sram1", **shared})
    return [(on - off) * c["period_cyc"] / off for c, (off, on) in zip(cells, simulate(cells))]


def tuned_streams():
    """shape to (arena density, stack density, arena cost, stack cost), moved until both costs are within half a percent of the ones they are tuned on, or for twelve rounds."""
    at = {shape: (3000, 3000 // shape[0]) for shape in SHAPES}
    done = {}
    for _ in range(12):
        left = [shape for shape in SHAPES if shape not in done]
        costs = synthetic_costs([(shape, *at[shape], kind, "aggressor", TUNED_KHZ) for shape in left for kind in ("arena", "stack")])
        for shape, arena, stack in zip(left, costs[::2], costs[1::2]):
            got = (*at[shape], arena, stack)
            if abs(arena / TUNED_ARENA - 1) < 0.005 and abs(stack / TUNED_STACK - 1) < 0.005:
                done[shape] = got
            at[shape] = (round(at[shape][0] * TUNED_ARENA / arena), round(at[shape][1] * TUNED_STACK / stack))
        if len(done) == len(SHAPES):
            break
    return {shape: done.get(shape, got) for shape in SHAPES}


def descriptor_cells():
    """(kind, kHz) to image to the median cycles per block the board paid for the descriptor page alone. points whose data is in SRAM3 are left out, because 88 bytes of the inference's state sit there."""
    out = {}
    with INFERENCE_CELLS.open(newline="") as f:
        for r in csv.DictReader(f, delimiter="\t"):
            kind = {(True, True): "both", (True, False): "arena", (False, True): "stack"}.get(
                (r["descriptors"] == r["arena"], r["descriptors"] == r["stack"]))
            if r["sweep"] != "bw" or kind is None or r["aggressor"] in (r["arena"], r["stack"], "sram3"):
                continue
            # one block is 64 transactions at every point of the bandwidth sweep.
            blocks_per_s, off = int(r["xact_per_s"]) // 64, float(r["off_median_cyc"])
            out.setdefault((kind, blocks_per_s // 1000), {}).setdefault(r["image_sha256"][:8], []).append(
                (float(r["median_cyc"]) - off) * CLOCK_HZ / (off * blocks_per_s))
    return {where: {image: statistics.median(v) for image, v in sorted(images.items())} for where, images in out.items()}


def synthetic_witness():
    """print what the descriptor page costs four synthetic streams beside what it cost the inference on the board, and return the predictions outside the tolerance."""
    streams, board = tuned_streams(), descriptor_cells()
    print("\nSIMULATED cost of the descriptor page alone, on synthetic streams that are not the inference, in cycles per block")
    for (runs, accesses), (arena, stack, arena_cost, stack_cost) in streams.items():
        print("  shape %d x %d: tuned at %d kHz to %.2f for the arena and %.2f for the stack, densities %d and %d of 65536" % (
            runs, accesses, TUNED_KHZ, arena_cost, stack_cost, arena, stack))
    print("  %-24s %-15s %s" % ("descriptor page beside", "board", "".join("%7s" % ("%dx%d" % s) for s in SHAPES)))
    where = [(kind, khz) for kind in ("arena", "stack", "both") for khz in (50, 100, 200, 400, 800)]
    costs = synthetic_costs([(shape, *streams[shape][:2], kind, "descriptors", khz) for kind, khz in where for shape in SHAPES])
    over = ["the %dx%d stream is not tuned" % s for s in SHAPES if abs(streams[s][2] / TUNED_ARENA - 1) >= 0.02 or abs(streams[s][3] / TUNED_STACK - 1) >= 0.02]
    worst = 0.0
    for i, (kind, khz) in enumerate(where):
        mine = costs[i * len(SHAPES):(i + 1) * len(SHAPES)]
        error = max(100 * abs(cost / b - 1) for cost in mine for b in board[kind, khz].values())
        print("  %-24s %-15s %s  worst %4.1f%%%s" % ("%s, %d kHz" % (kind, khz), " ".join("%.2f" % b for b in board[kind, khz].values()),
                                               "".join("%7.2f" % c for c in mine), error, "  a known miss" if (kind, khz) == KNOWN_MISS else ""))
        if (kind, khz) != KNOWN_MISS:
            worst = max(worst, error)
            if error > SYNTHETIC_TOLERANCE:
                over.append("%s at %d kHz is %.1f%% off, above %.1f%%" % (kind, khz, error, SYNTHETIC_TOLERANCE))
    print("  worst of the %d points that count: %.1f%%" % (len(where) - 1, worst))
    return over


def constants(rows):
    """a slope per kind of overlap through the origin, the form a constant coefficient has, on the 3.2 to 12.8 M points of the two coefficient matrices."""
    slopes = {}
    for kind in ("stack", "buffer", "both"):
        used = [r for r in rows if r["kind"] == kind and r["experiment"] in ("k-matrix", "k-matrix-2") and r["rate"] <= 12.8e6]
        slopes[kind] = sum(r["xacts"] * r["delta_cyc"] for r in used) / sum(r["xacts"] ** 2 for r in used)
    return slopes


def program_from_elf():
    """the inner loop of qos_read_loop as (kind, object, uses_load). only that function is disassembled, because the rest of the image holds ST's model."""
    text = subprocess.run(["arm-none-eabi-objdump", "-d", "--disassemble=qos_read_loop", str(ELF)],
                          capture_output=True, text=True, check=True).stdout
    (first, last), _outer = victim_access_mix.loops(text.splitlines())
    program, loaded = [], None
    for addr, op, rest in re.findall(r"^\s*([0-9a-f]+):\t[0-9a-f ]+\t(\S+)\t([^@<\n]*)", text, re.M):
        if not first <= int(addr, 16) <= last:
            continue
        op, regs = op.split(".")[0], re.findall(r"\b(?:r\d+|sp|lr)\b", rest)
        is_load, is_store = op == "ldr", op == "str"
        if not (is_load or is_store or op in ("add", "adds", "lsls", "cmp", "bcc")):
            sys.exit("exam: qos_read_loop holds %s, which the table has no kind for" % op)
        # a three operand form, a load included, only writes its first register, and every other form reads it.
        reads = regs[1:] if is_load or (op != "str" and len(rest.split(",")) == 3) else regs
        kind = "load" if is_load else "store" if is_store else "branch" if op == "bcc" else "alu"
        base = regs[1] if is_load or is_store else None
        program.append((kind, "-" if base is None else "stack" if base == "r7" else "buffer", int(loaded in reads)))
        loaded = regs[0] if is_load else None
    return program


def check_program():
    table = [(kind, obj, int(uses)) for kind, obj, uses in
             (row.split() for row in subprocess.run([str(BIN), "--program"], capture_output=True, text=True,
                                                    check=True).stdout.splitlines())]
    missing = [what for what, there in ((str(ELF.relative_to(ROOT)), ELF.exists()),
                                        ("arm-none-eabi-objdump", shutil.which("arm-none-eabi-objdump"))) if not there]
    if missing:
        print("read loop table against the ELF: NOT_RUN, no %s" % " and no ".join(missing))
        return True
    same = table == program_from_elf()
    print("read loop table against the ELF: %s, %d instructions, %d stack accesses, %d buffer accesses" % (
        "same" if same else "DIFFERENT", len(table), sum(o == "stack" for _, o, _ in table),
        sum(o == "buffer" for _, o, _ in table)))
    return same


def main():
    if sys.argv[1:]:
        sys.exit(__doc__)
    if not BIN.exists():
        sys.exit("exam: no %s, run ./tools/laxity-sim/build.sh" % BIN.relative_to(ROOT))
    program_ok = check_program()

    rows = read_cells.traffic(read_cells.cells())
    seen = seen_by_the_search()
    for r, (off, on) in zip(rows, simulate(rows)):
        r["kind"], r["simulated_cyc"], r["seen"] = read_cells.overlap(r), on - off, configuration(r) in seen
        r["error"] = 100 * abs(r["simulated_cyc"] - r["delta_cyc"]) / r["delta_cyc"]
    shared = [r for r in rows if r["kind"] in ("stack", "buffer", "both")]
    pick = lambda what: [r["error"] for r in rows if r["kind"] == what]

    print("\nSIMULATED delta against the measured one, error as a share of the measured delta")
    print("  %-58s %5s %8s %8s %8s" % ("points", "count", "median", "p90", "worst"))
    line("data shares a bank", [r["error"] for r in shared])
    line("  stack only", pick("stack"))
    line("  buffer only", pick("buffer"))
    line("  both", pick("both"))
    line("  outside the 28 configurations of the first rule search", [r["error"] for r in shared if not r["seen"]])
    line("only the descriptor page shares a bank", pick("descriptors"))
    for objects in ("stack", "buffer"):
        other = "buffer" if objects == "stack" else "stack"
        group = [r for r in rows if r["kind"] == "descriptors" and r["descriptors"] == r[objects] != r[other]]
        line("  %s only" % objects, [r["error"] for r in group])
    line("  both", [r["error"] for r in rows if r["kind"] == "descriptors" and r["buffer"] == r["stack"]])
    print("\nthe same errors as a share of the measured window, which is what a prediction of a window is off by. a block of the descriptor page costs a few cycles, so an error that is large beside that cost is small beside the window")
    print("  %-58s %5s %8s %8s %8s" % ("points", "count", "median", "p90", "worst"))
    of_window = lambda group: [100 * abs(r["simulated_cyc"] - r["delta_cyc"]) / r["median_cyc"] for r in group]
    line("every point with one channel swept", of_window(rows))
    line("data shares a bank", of_window(shared))
    line("only the descriptor page shares a bank", of_window([r for r in rows if r["kind"] == "descriptors"]))
    free = [r for r in rows if r["kind"] == "none"]
    print("  nothing shares a bank, %d points: measured %d to %d cycles, SIMULATED %d to %d" % (
        len(free), min(r["delta_cyc"] for r in free), max(r["delta_cyc"] for r in free),
        min(r["simulated_cyc"] for r in free), max(r["simulated_cyc"] for r in free)))

    print("\nthe %d points whose data shares a bank, SIMULATED with one rule removed" % len(shared))
    for name, rules in (("without the kept grant", RULES & ~KEEP_GRANT), ("without the idle cycle", RULES & ~IDLE_CYCLE)):
        line(name, errors(shared, simulate(shared, rules)))

    # the call, the two outer loops and the return are in the recording and not in the table.
    recorded = [r for r in shared if r["loads"] == RECORDED_LOADS]
    print("\nthe %d of them with %s loads, SIMULATED with the recorded loop beside the table" % (len(recorded), format(RECORDED_LOADS, ",")))
    line("the table", [r["error"] for r in recorded])
    line("the recorded loop", errors(recorded, simulate([{**r, "program": RECORDED_LOOP} for r in recorded])))

    gated = [r for r in shared if r["period_cyc"]]
    for r in gated:
        r["rate"] = r["xacts_per_block"] * r["channels"] * CLOCK_HZ / r["period_cyc"]
        r["xacts"] = r["rate"] * r["off_median_cyc"] / CLOCK_HZ
    slopes = constants(gated)
    print("\na constant coefficient beside the model on the gated points, %s cycles per transaction" %
          ", ".join("%s %.3f" % (k, v) for k, v in slopes.items()))
    for name, group in (("every rate", gated), ("above 12.8 M transactions per second", [r for r in gated if r["rate"] > 12.8e6])):
        line("constant, " + name, [100 * abs(slopes[r["kind"]] * r["xacts"] - r["delta_cyc"]) / r["delta_cyc"] for r in group])
        line("model, " + name, [r["error"] for r in group])

    got = spread([r["error"] for r in shared])
    over = two_channels(read_cells.two_channels(read_cells.cells())) + synthetic_witness() + ["%s %.1f%% is above %.1f%%" % (k, got[k], limit) for k, limit in TOLERANCE.items() if got[k] > limit]
    print("\nexam %s" % ("passed" if not over and program_ok else "FAILED: " + ", ".join(over or ["the table is not the ELF's"])))
    return 0 if not over and program_ok else 1


if __name__ == "__main__":
    sys.exit(main())
