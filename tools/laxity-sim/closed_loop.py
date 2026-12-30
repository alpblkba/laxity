#!/usr/bin/env python3
"""check that a placement costs no more than the high end laxity audit prints for it, on placements whose cost the bank model knows.

    ./tools/laxity-sim/closed_loop.py    needs build/laxity-sim/bank_cells, and builds the laxity binary it runs

every cost here is SIMULATED. the project is the read loop with its buffer and its stack as two movable objects, beside one requester whose descriptor page is in SRAM4. the coefficients are derived the way bench/sweeps/coefficient_ranges.py derives the filed ones, from the two campaigns that isolate one object, and the audit then prices all 27 combinations of buffer, stack and data region at the five rates of the bandwidth sweep. the model treats the three banks alike, so a case that overlaps in one object alone repeats a point its range was derived from, and the cases that overlap in both are the ones that can miss.

it then asks at the places the ranges were not derived from: rates between the points of the sweep, blocks of 1 to 256 transactions, and two channels in one bank, whose rates the audit gets as one sum. no capture has a block shorter than 32 transactions, so everything said about shorter ones is the model's word alone. what costs more than the high end there is listed in KNOWN_ABOVE, by overlap, channels, block length and rate band and with the worst ratio. it exits 1 when a case costs more and is not listed, or when a listed ratio is no longer the worst one.
"""

import concurrent.futures
import itertools
import math
import os
import pathlib
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / "bench" / "sweeps"))
import campaign_report
import coefficient_ranges
import exam
import laxity_toml
import read_cells
from coefficient_ranges import CLOCK_HZ

REGIONS = ("sram1", "sram2", "sram3")
SWEEP = "bw"
LOADS = 8192
SHORTEST_RECORDED = 32
LENGTHS = (1, 4, 16, 64, 256)
# one placement for each overlap, since the model treats the three banks alike.
PLACEMENTS = {"buffer": ("sram1", "sram2", "sram1"), "stack": ("sram2", "sram1", "sram1"), "both": ("sram1", "sram1", "sram1")}
# the points of the bandwidth sweep in transactions per second, which are the edges of the rate bands.
EDGES = tuple(rate for _, rate in campaign_report.RATES[SWEEP][1:])
CHANNELS = {"one": "one channel", "pair": "two on one trigger", "drift": "two on their own triggers"}
# a block of 1 is a memory copy here, with a descriptor read after every transaction. a peripheral that moves one item per request costs less than those rows say, because it touches the bank once per transaction and reads its descriptor only when the block ends. part_test.c prints what it costs.
# (overlap, channels, transactions per block, lower edge of the rate band in M transactions per second) to the worst cost in it as a multiple of the audit's high end, rounded up. some short blocks cost so much because their trigger locks to the read loop: with one transaction every 37 cycles an iteration settles at 111 cycles, which is three periods, and every trigger meets the same instruction.
KNOWN_ABOVE = {
    ("buffer", "one", 1, 3.2): 6.39, ("buffer", "one", 1, 6.4): 5.40, ("buffer", "one", 1, 12.8): 2.77, ("buffer", "one", 1, 25.6): 1.39,
    ("buffer", "one", 4, 3.2): 2.33, ("buffer", "one", 4, 6.4): 1.52, ("buffer", "one", 4, 12.8): 1.85, ("buffer", "one", 4, 25.6): 1.66,
    ("buffer", "one", 16, 3.2): 1.15, ("buffer", "one", 16, 6.4): 1.35, ("buffer", "one", 16, 12.8): 1.17, ("buffer", "one", 16, 25.6): 1.38,
    ("buffer", "one", 64, 25.6): 1.04,
    ("buffer", "drift", 64, 25.6): 1.01,
    ("stack", "one", 1, 3.2): 2.66, ("stack", "one", 1, 6.4): 2.77, ("stack", "one", 1, 12.8): 1.87,
    ("stack", "one", 4, 3.2): 1.04, ("stack", "one", 4, 6.4): 1.07, ("stack", "one", 4, 12.8): 1.23, ("stack", "one", 4, 25.6): 1.04,
    ("stack", "one", 16, 25.6): 1.11,
    ("stack", "one", 64, 25.6): 1.15,
    ("stack", "one", 256, 25.6): 1.16,
    ("stack", "pair", 64, 25.6): 1.15,
    ("stack", "drift", 64, 25.6): 1.11,
    ("both", "one", 1, 3.2): 2.07, ("both", "one", 1, 6.4): 2.16, ("both", "one", 1, 12.8): 1.46,
    ("both", "one", 4, 6.4): 1.02, ("both", "one", 4, 12.8): 1.04,
}


def cases():
    """every placement at every rate, with its SIMULATED cost."""
    points = read_cells.sweep_table(read_cells.FIRMWARE.read_text())[SWEEP]
    out = []
    for buffer, stack, data in itertools.product(REGIONS, repeat=3):
        for (channels, xacts, period, width), (_, rate) in zip(points, campaign_report.RATES[SWEEP][1:]):
            out.append({"buffer": buffer, "stack": stack, "aggressor": data, "descriptors": "sram4", "loads": LOADS,
                        "channels": channels, "xacts_per_block": xacts, "width": width, "period_cyc": period, "rate": rate})
    for c, (off, on) in zip(out, exam.simulate(out)):
        c["window_cyc"], c["delta_cyc"] = off, on - off
        c["cost"] = c["delta_cyc"] / (c["rate"] * off / CLOCK_HZ)
        c["kind"] = read_cells.overlap(c)
    return out


def harder_cases():
    """one overlap at a time, at rates between the sweep points, with every block length and with two channels."""
    out = []

    def add(overlap, channels, xacts, period, rate, **more):
        buffer, stack, data = PLACEMENTS[overlap]
        if EDGES[0] <= rate <= EDGES[-1]:
            out.append({"buffer": buffer, "stack": stack, "aggressor": data, "descriptors": "sram4", "loads": LOADS, "width": 4,
                        "channels": 2 if channels == "pair" else 1, "xacts_per_block": xacts, "period_cyc": period, "rate": round(rate),
                        "kind": overlap, "set": channels, **more})

    for overlap in PLACEMENTS:
        for xacts in LENGTHS:
            slowest, fastest = xacts * CLOCK_HZ // EDGES[0], max(1, xacts * CLOCK_HZ // EDGES[-1])
            # the points of the sweep, and at most 65 periods between them evenly spread over the octaves, or four times as many for the length of the sweep.
            steps = 256 if xacts == 64 else 64
            between = {round(fastest * (slowest / fastest) ** (i / steps)) for i in range(steps + 1)}
            for period in sorted(between | {round(xacts * CLOCK_HZ / rate) for rate in EDGES}):
                add(overlap, "one", xacts, period, xacts * CLOCK_HZ / period)
        for i in range(65):
            period = round(400 * 16 ** (i / 64))
            add(overlap, "pair", 64, period, 2 * 64 * CLOCK_HZ / period)
            second = period * 3 // 2 + 1
            add(overlap, "drift", 64, period, 64 * CLOCK_HZ * (1 / period + 1 / second), has_second=True, second_xacts_per_block=64,
                second_period_cyc=second, second_region=PLACEMENTS[overlap][2])
    for c, (off, on) in zip(out, exam.simulate(out)):
        c["window_cyc"], c["delta_cyc"] = off, on - off
        c["cost"] = c["delta_cyc"] / (c["rate"] * off / CLOCK_HZ)
    return out


def band(rate):
    """the lower edge of the band a rate is in, in M transactions per second. an edge belongs to the band above it, and the last one to the band below."""
    return max(e for e in EDGES[:-1] if e <= max(rate, EDGES[0])) / 1e6


def report_harder(all_harder):
    """print what the harder cases cost against the high end, and return the lines that differ from KNOWN_ABOVE."""
    worst = {}
    for c in all_harder:
        key = (c["kind"], c["set"], c["xacts_per_block"], band(c["rate"]))
        if key not in worst or c["delta_cyc"] / c["high"] > worst[key]["delta_cyc"] / worst[key]["high"]:
            worst[key] = c
    above = {key: math.ceil(100 * c["delta_cyc"] / c["high"]) / 100 for key, c in worst.items() if c["delta_cyc"] > c["high"]}
    print("\n%d harder cases, SIMULATED: %d cost more than the audit's high end, in %d of %d groups" % (
        len(all_harder), sum(c["delta_cyc"] > c["high"] for c in all_harder), len(above), len(worst)))
    print("SIMULATED cycles per transaction by block length at 12.8 M transactions per second, or 13.3 M for blocks of 1")
    print("  %-8s %s" % ("overlap", "".join("%9d" % n for n in LENGTHS)))
    for overlap in PLACEMENTS:
        near = [next(c for c in all_harder if (c["kind"], c["set"], c["xacts_per_block"], c["period_cyc"]) == (overlap, "one", n, round(12.5 * n)))
                for n in LENGTHS]
        print("  %-8s %s" % (overlap, "".join("%9.3f" % c["cost"] for c in near)))
    print("  no capture has a block shorter than %d transactions, so the columns 1, 4 and 16 are the model's word alone" % SHORTEST_RECORDED)
    long_blocks = [ratio for key, ratio in above.items() if key[2] >= SHORTEST_RECORDED]
    print("the worst costs %.2f times the high end, and %.2f times among blocks as long as a recorded one" % (
        max(above.values(), default=0), max(long_blocks, default=0)))
    print("groups that cost more than the high end, with the worst case of each")
    print("  %-8s %-26s %6s  %-20s %6s  %s" % ("overlap", "channels", "block", "M xact/s", "ratio", "at"))
    for key in sorted(above, key=lambda k: -above[k]):
        overlap, channels, xacts, low = key
        c = worst[key]
        print("  %-8s %-26s %6d  %-20s %6.2f  a period of %d cycles, %.3f cycles per transaction%s" % (
            overlap, CHANNELS[channels], xacts, "%.1f to %.1f" % (low, 2 * low), above[key], c["period_cyc"], c["cost"],
            "" if key in KNOWN_ABOVE else ", NEW"))
    return ["%s: %s, listed as %s" % (key, above.get(key, "not above the high end"), KNOWN_ABOVE.get(key, "nothing"))
            for key in sorted(above.keys() | KNOWN_ABOVE.keys()) if above.get(key) != KNOWN_ABOVE.get(key)]


def ranges(all_cases):
    """object to its (minimum, maximum) from the campaign that puts that object alone beside the traffic, one placement over the sweep, as a capture on the board is."""
    return {obj: coefficient_ranges.outwards([c["cost"] for c in all_cases if (c["buffer"], c["stack"], c["aggressor"]) == where],
                                             "mean") for obj, where in PLACEMENTS.items() if obj != "both"}


def write_project(directory, derived, window_cyc):
    """the parts of the project that do not change with the case."""
    # both objects are carved out of one reservation that spans the three banks, as in the firmware, since the audit takes --place only for an object placed at run time.
    (directory / "objects.toml").write_text(
        'schema_version = 1\nplatform = "stm32u585"\n\n[[object]]\nname = "span"\naddr = 0x20002000\nbytes = 0x55000\n'
        'section = ".bss"\nregion_ids = ["sram1", "sram2", "sram3"]\nstart_region = "sram1"\n')
    # the schema wants a 64 digit image hash, and no image produced these numbers.
    (directory / "characterisation.toml").write_text(
        '# SIMULATED by tools/laxity-sim, not a measurement.\nschema_version = 1\nplatform = "stm32u585"\nresolution = "region"\n'
        '\n[[campaign]]\nname = "SIMULATED"\nnote = "SIMULATED by the bank model"\nimage_sha256 = "%s"\ndate = "2026-12-30"\n'
        'captures = ["SIMULATED"]\n' % ("0" * 64) + "".join(
            '\n[[coefficient]]\nobject = "%s"\nrequester = "gpdma1"\nendpoint = "data"\nbasis = "mean"\nminimum = %.3f\n'
            'maximum = %.3f\ncells = %d\ncampaign = "SIMULATED"\n' % (obj, low, high, len(campaign_report.RATES[SWEEP]) - 1)
            for obj, (low, high) in derived.items()))
    return ('schema_version = 1\nplatform = "stm32u585"\nobject_table = "../objects.toml"\n'
            'profile = "%s/profiles/stm32u585.toml"\ncharacterisation = "../characterisation.toml"\n'
            '\n[workload.read_loop]\nwindow_cycles = %d\n' % (ROOT, window_cyc) + "".join(
                '\n[[object]]\nworkload = "read_loop"\nname = "%s"\nsymbol = "span"\nsymbol_kind = "reservation"\nsize = 4096\n'
                'movable = true\nregions = ["sram1", "sram2", "sram3"]\n' % obj for obj in ("buffer", "stack")))


def audited(case, directory, project, laxity):
    """(low, high) in cycles, as laxity audit prints them for one case."""
    where = pathlib.Path(tempfile.mkdtemp(dir=directory))
    (where / "laxity.toml").write_text(project + "".join(
        '\n[[requester]]\nname = "gpdma1"\nendpoint = "%s"\nregion = "%s"\ntransactions_per_second = %d\n' % (endpoint, region, case["rate"])
        for endpoint, region in (("data", case["aggressor"]), ("descriptors", case["descriptors"]))))
    done = subprocess.run([laxity, "audit", "--format", "toml", "--place", "buffer=" + case["buffer"], "--place", "stack=" + case["stack"]],
                          cwd=where, capture_output=True, text=True)
    if done.returncode:
        sys.exit("laxity audit exited %d on %s\n%s" % (done.returncode, where.name, done.stderr))
    total = laxity_toml.loads(done.stdout)["total"]
    if "cycles_high" not in total:
        sys.exit("laxity audit forms no upper bound on %s: %s" % (where.name, total))
    return total["cycles_low"], total["cycles_high"]


def main():
    if sys.argv[1:]:
        sys.exit(__doc__)
    subprocess.run(["cargo", "build", "-q", "-p", "laxity", "--locked"], cwd=ROOT, check=True)
    laxity = str(ROOT / os.environ.get("CARGO_TARGET_DIR", "target") / "debug" / "laxity")
    all_cases, all_harder = cases(), harder_cases()
    derived = ranges(all_cases)
    with tempfile.TemporaryDirectory(prefix="laxity-closed-loop-") as temp:
        directory = pathlib.Path(temp)
        project = write_project(directory, derived, all_cases[0]["window_cyc"])
        with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
            for c, (low, high) in zip(all_cases + all_harder, pool.map(lambda c: audited(c, directory, project, laxity), all_cases + all_harder)):
                c["low"], c["high"] = low, high

    print("SIMULATED ranges, cycles per transaction: " + ", ".join("%s %.3f to %.3f" % (o, *r) for o, r in derived.items()))
    above = [c for c in all_cases if c["delta_cyc"] > c["high"]]
    below = [c for c in all_cases if c["delta_cyc"] < c["low"]]
    print("%d cases: %d cost more than the audit's high end, %d less than its low end" % (len(all_cases), len(above), len(below)))
    print("  %-22s %6s %6s %6s" % ("overlap", "cases", "above", "below"))
    for kind in ("none", "buffer", "stack", "both"):
        print("  %-22s %6d %6d %6d" % (kind, *(sum(c["kind"] == kind for c in group) for group in (all_cases, above, below))))
    print("both objects in the requester's bank, SIMULATED cost against the audit's range in cycles")
    for c in all_cases:
        if c["kind"] == "both" and c["buffer"] == "sram1":
            print("  %5.1f M xact/s  cost %6.0f  audit %6d to %6d  high end %.2f times the cost" % (
                c["rate"] / 1e6, c["delta_cyc"], c["low"], c["high"], c["high"] / c["delta_cyc"]))
    for c in above:
        print("above: buffer %(buffer)s, stack %(stack)s, data %(aggressor)s, %(rate)d xact/s, cost %(delta_cyc).1f against %(high)d" % c)
    changed = report_harder(all_harder)
    for line in changed:
        print("differs from KNOWN_ABOVE: " + line)
    # the probe declares its windows with these high ends.
    probe = (ROOT / "tools" / "laxity-sim" / "probe_test.c").read_text()
    for obj, (_, high) in derived.items():
        if "#define %s_MILLICYC %*du\n" % (obj.upper(), 4 if obj == "stack" else 3, round(1000 * high)) not in probe.replace("  ", " "):
            changed.append(obj)
            print("probe_test.c does not have %s_MILLICYC %d" % (obj.upper(), round(1000 * high)))
    return 1 if above or changed else 0


if __name__ == "__main__":
    sys.exit(main())
