#!/usr/bin/env python3
"""check that a placement costs no more than the high end laxity audit prints for it, on placements whose cost the bank model knows.

    ./tools/laxity-sim/closed_loop.py    needs build/laxity-sim/bank_cells, and builds the laxity binary it runs

every cost here is SIMULATED. the project is the read loop with its buffer and its stack as two movable objects, beside one requester whose descriptor page is in SRAM4. the coefficients are derived the way bench/sweeps/coefficient_ranges.py derives the filed ones, from the two campaigns that isolate one object, and the audit then prices all 27 combinations of buffer, stack and data region at the five rates of the bandwidth sweep. the model treats the three banks alike, so a case that overlaps in one object alone repeats a point its range was derived from, and the cases that overlap in both are the ones that can miss. it exits 1 when a case costs more than the high end and is not a known one, or when a known one no longer does.
"""

import concurrent.futures
import itertools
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
# (buffer, stack, data, transactions per second) of the cases known to cost more than the high end.
KNOWN_ABOVE = set()


def cases():
    """every placement at every rate, with its SIMULATED cost."""
    points = read_cells.sweep_table(read_cells.FIRMWARE.read_text())[SWEEP]
    out = []
    for buffer, stack, data in itertools.product(REGIONS, repeat=3):
        for (channels, xacts, period), (_, rate) in zip(points, campaign_report.RATES[SWEEP][1:]):
            out.append({"buffer": buffer, "stack": stack, "aggressor": data, "descriptors": "sram4", "loads": LOADS,
                        "channels": channels, "xacts_per_block": xacts, "period_cyc": period, "rate": rate})
    for c, (off, on) in zip(out, exam.simulate(out)):
        c["window_cyc"], c["delta_cyc"] = off, on - off
        c["cost"] = c["delta_cyc"] / (c["rate"] * off / CLOCK_HZ)
        c["kind"] = read_cells.overlap(c)
    return out


def ranges(all_cases):
    """object to its (minimum, maximum) from the campaign that puts that object alone beside the traffic, one placement over the sweep, as a capture on the board is."""
    placements = {"buffer": ("sram1", "sram2", "sram1"), "stack": ("sram2", "sram1", "sram1")}
    return {obj: coefficient_ranges.outwards([c["cost"] for c in all_cases if (c["buffer"], c["stack"], c["aggressor"]) == where],
                                             "mean") for obj, where in placements.items()}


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
    where = directory / ("%(buffer)s-%(stack)s-%(aggressor)s-%(rate)d" % case)
    where.mkdir()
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


def name(case):
    return (case["buffer"], case["stack"], case["aggressor"], case["rate"])


def main():
    if sys.argv[1:]:
        sys.exit(__doc__)
    subprocess.run(["cargo", "build", "-q", "-p", "laxity", "--locked"], cwd=ROOT, check=True)
    laxity = str(ROOT / os.environ.get("CARGO_TARGET_DIR", "target") / "debug" / "laxity")
    all_cases = cases()
    derived = ranges(all_cases)
    with tempfile.TemporaryDirectory(prefix="laxity-closed-loop-") as temp:
        directory = pathlib.Path(temp)
        project = write_project(directory, derived, all_cases[0]["window_cyc"])
        with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
            for c, (low, high) in zip(all_cases, pool.map(lambda c: audited(c, directory, project, laxity), all_cases)):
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
        print("above: buffer %s, stack %s, data %s, %d xact/s, cost %.1f against %d%s" % (
            *name(c), c["delta_cyc"], c["high"], ", known" if name(c) in KNOWN_ABOVE else ", NEW"))
    gone = KNOWN_ABOVE - {name(c) for c in above}
    for case in sorted(gone):
        print("known case no longer above the high end, take it out of KNOWN_ABOVE: %s" % (case,))
    return 1 if gone or {name(c) for c in above} - KNOWN_ABOVE else 0


if __name__ == "__main__":
    sys.exit(main())
