#!/usr/bin/env python3
"""compare the contention cost of an inference pass that meets the DMA blocks at a fixed phase of the trigger with the cost averaged over the phases.

    ./bench/sweeps/phase_cells.py --refresh   rewrite phase_cells.tsv from results/raw/
    ./bench/sweeps/phase_cells.py             print the table from phase_cells.tsv

the firmware restarts the trigger timer whenever the sweep point changes, so a pass whose predecessor carried another point starts at phase zero and most passes of a point meet the blocks at the same places. a pass whose predecessor carried the same point does not restart it, and release_cyc gives its phase against the last restart.

phase_cells.tsv is tracked because results/raw/ is not. one row is one point of one capture. the averaged window is the mean of 16 phase bins weighted equally, each bin holding the mean of its passes, over the bins that hold any.
"""

import concurrent.futures
import csv
import pathlib
import re
import statistics
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "bench" / "sweeps"))
import campaign_report
import telemetry_parse
from coefficient_ranges import CLOCK_HZ

CELLS = ROOT / "bench" / "sweeps" / "phase_cells.tsv"
# the image that ran the bandwidth sweep with the descriptor page away from the arena and the stack.
IMAGE = "653627b4"
BINS = 16
COLUMNS = ["capture", "campaign", "image_sha256", "arena", "stack", "aggressor", "descriptors", "period_cyc", "off_median_cyc",
           "fixed_passes", "fixed_median_cyc", "shifted_passes", "bins", "averaged_cyc"]


def phases(records, period_of):
    """(point, phase in cycles, exec_cyc, restarted) for every pass with traffic whose phase is known. a gap in the sequence numbers drops the anchor until the point changes again."""
    out, anchor, previous = [], None, None
    for r in records:
        point = r["aggressor_idx"] >> 8
        if previous is None or r["seq"] != previous["seq"] + 1:
            anchor = None
        restarted = previous is not None and r["seq"] == previous["seq"] + 1 and point != previous["aggressor_idx"] >> 8
        if restarted:
            anchor = r["release_cyc"]
        previous = r
        if point and anchor is not None:
            # release_cyc wraps at 32 bits, and the difference is taken modulo the same.
            out.append((point, (r["release_cyc"] - anchor) % 2**32 % period_of[point], r["exec_cyc"], restarted))
    return out


def rows_of(run_dir):
    kv = campaign_report.read_kv(run_dir / "stress.txt")
    build = campaign_report.read_kv(run_dir / "build.txt")
    if int(build.get("sysclk_hz", 0)) != CLOCK_HZ:
        sys.exit("%s: sysclk_hz is %s, and the periods assume %d" % (run_dir.name, build.get("sysclk_hz"), CLOCK_HZ))
    # campaign_report.load takes only the campaigns it lists, and the placement determinism captures are not among them.
    _, _, _, records = telemetry_parse.parse((run_dir / "telemetry.bin").read_bytes())
    desc = re.search(r"\bdesc=(\d)\(", kv.get("status_line", ""))
    if desc is None:
        sys.exit("%s: no desc= in the status line" % run_dir.name)
    blocks_per_s = campaign_report.BLOCKS[kv["sweep"]]
    period_of = [CLOCK_HZ // b if b else 0 for b in blocks_per_s]
    off = statistics.median(r["exec_cyc"] for r in records if r["aggressor_idx"] >> 8 == 0)
    known = phases(records, period_of)
    rows = []
    for point in range(1, len(period_of)):
        mine = [k for k in known if k[0] == point]
        fixed = [cyc for _, _, cyc, restarted in mine if restarted]
        bins = {}
        for _, phase, cyc, _ in mine:
            bins.setdefault(phase * BINS // period_of[point], []).append(cyc)
        rows.append([run_dir.name, kv["campaign"], build["image_sha256"], kv["arena_region"], kv["stack_region"],
                     kv["aggressor_region"], "sram" + desc.group(1), period_of[point], off, len(fixed),
                     statistics.median(fixed), len(mine) - len(fixed), len(bins),
                     round(statistics.mean(statistics.mean(b) for b in bins.values()), 2)])
    return rows


def wanted(run_dir):
    kv = campaign_report.read_kv(run_dir / "stress.txt")
    image = campaign_report.read_kv(run_dir / "build.txt").get("image_sha256", "")
    return image.startswith(IMAGE) and kv.get("victim") == "inference" and kv.get("sweep") == "bw" and "void" not in kv


def refresh():
    dirs = [d for d in sorted((ROOT / "results" / "raw").iterdir()) if d.is_dir() and wanted(d)]
    with concurrent.futures.ProcessPoolExecutor() as pool:
        rows = [row for part in pool.map(rows_of, dirs) for row in part]
    with CELLS.open("w", newline="") as f:
        out = csv.writer(f, delimiter="\t", lineterminator="\n")
        out.writerow(COLUMNS)
        out.writerows(rows)
    print("wrote %d points to %s" % (len(rows), CELLS.relative_to(ROOT)))


def cells(path=CELLS):
    with path.open(newline="") as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    for r in rows:
        for key in ("period_cyc", "fixed_passes", "shifted_passes", "bins"):
            r[key] = int(r[key])
        off, fixed, averaged = (float(r[k]) for k in ("off_median_cyc", "fixed_median_cyc", "averaged_cyc"))
        # the blocks that fall in a window are those of the contended window, which is up to 4 percent longer than the quiet one.
        blocks = fixed / r["period_cyc"]
        r["fixed"], r["averaged"] = (fixed - off) / blocks, (averaged - off) / blocks
    return rows


def table(rows):
    """trigger period to the mean over captures of (arena fixed, arena averaged, stack fixed, stack averaged) in cycles per block, from the captures where exactly one of the two shares the aggressor's bank and the descriptor page shares neither's."""
    clean = [r for r in rows if r["descriptors"] not in (r["arena"], r["stack"])
             and (r["arena"] == r["aggressor"]) != (r["stack"] == r["aggressor"])]
    out = {}
    for period in sorted({r["period_cyc"] for r in clean}, reverse=True):
        out[period] = [statistics.mean(r[how] for r in clean if r["period_cyc"] == period and r[obj] == r["aggressor"])
                       for obj in ("arena", "stack") for how in ("fixed", "averaged")]
    return out


def main():
    if sys.argv[1:] == ["--refresh"]:
        refresh()
        return
    if sys.argv[1:]:
        sys.exit(__doc__)
    rows = cells()
    print("measured cycles per block on image %s, %d captures on file" % (IMAGE, len({r["capture"] for r in rows})))
    print("  %-8s %12s %15s %12s %15s" % ("trigger", "arena, fixed", "arena, averaged", "stack, fixed", "stack, averaged"))
    for period, values in table(rows).items():
        print("  %4d kHz %12.2f %15.2f %12.2f %15.2f" % ((CLOCK_HZ // period // 1000,) + tuple(values)))


if __name__ == "__main__":
    main()
