#!/usr/bin/env python3
"""derive the ranges of the contention coefficients from the recorded inference captures, and compare every point the ranges price with the cost they put on it.

    ./bench/sweeps/coefficient_ranges.py --refresh   rewrite cells.tsv from results/raw/
    ./bench/sweeps/coefficient_ranges.py             print the ranges and the coverage table from cells.tsv

cells.tsv is tracked because results/raw/ is not, so the ranges and the check against them can be rerun on a machine that holds no capture. one row is one nonzero rate point of one inference capture. the cost of a point is its median delta divided by the aggressor transactions in its window, where the window is the median with the aggressor off.
"""

import csv
import math
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "bench" / "sweeps"))
import campaign_report

CELLS = ROOT / "bench" / "sweeps" / "cells.tsv"
COLUMNS = ["capture", "campaign", "experiment", "image_sha256", "arena", "stack", "aggressor", "descriptors",
           "sweep", "point", "xact_per_s", "records", "off_median_cyc", "median_cyc", "p99_cyc"]
# every capture in these campaigns was taken at this clock, and refresh refuses one that was not, since the file carries no clock column.
CLOCK_HZ = 160000000
# runtime.state is linked into SRAM3 and no knob moves it.
STATE_REGION = "sram3"


def refresh():
    rows = []
    for cap in campaign_report.captures(sorted((ROOT / "results" / "raw").iterdir())):
        kv = cap["kv"]
        if kv.get("victim") != "inference" or cap["restarts"] or cap["wrong_region"] or cap["base"] is None:
            continue
        if not kv.get("arena_region") or not kv.get("stack_region"):
            continue
        # the descriptor page comes from the status line, since the arena-or-stack captures have no descriptor_region key.
        desc = re.search(r"\bdesc=(\d)\(", kv.get("status_line", ""))
        if desc is None:
            sys.exit("%s: no desc= in the status line" % cap["dir"])
        nominal = int(campaign_report.read_kv(ROOT / "results" / "raw" / cap["dir"] / "build.txt").get("sysclk_hz", 0))
        if nominal != CLOCK_HZ:
            sys.exit("%s: sysclk_hz is %d, and cells.tsv assumes %d" % (cap["dir"], nominal, CLOCK_HZ))
        image = campaign_report.read_kv(ROOT / "results" / "raw" / cap["dir"] / "build.txt").get("image_sha256", "")
        for r in cap["rows"]:
            if r["xact_s"] == 0 or not r["advanced"]:
                continue
            rows.append([cap["dir"], kv["campaign"], kv.get("experiment", ""), image, kv["arena_region"],
                         kv["stack_region"], kv["aggressor_region"], "sram" + desc.group(1), kv["sweep"],
                         r["point"], r["xact_s"], r["n"], cap["base"], r["median"], r["p99"]])
    with CELLS.open("w", newline="") as f:
        out = csv.writer(f, delimiter="\t", lineterminator="\n")
        out.writerow(COLUMNS)
        out.writerows(rows)
    print("wrote %d points to %s" % (len(rows), CELLS.relative_to(ROOT)))


def cells(path=CELLS):
    with path.open(newline="") as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    for r in rows:
        for key in ("off_median_cyc", "median_cyc", "p99_cyc"):
            r[key] = float(r[key])
        r["xact_per_s"] = int(r["xact_per_s"])
        r["xacts"] = r["xact_per_s"] * r["off_median_cyc"] / CLOCK_HZ
        r["delta_cyc"] = r["median_cyc"] - r["off_median_cyc"]
        r["cost"] = r["delta_cyc"] / r["xacts"]
    return rows


def elsewhere(r, *objects):
    return all(r[o] != r["aggressor"] for o in objects)


# each row is object, endpoint, the region it is filed for (None for every region), basis, and the points it is derived from.
SELECTIONS = [
    ("arena", "data", None, "mean", lambda r: r["campaign"] == "descriptor-free-2026-09-26" and r["experiment"] == "cell"
     and r["arena"] == r["aggressor"] and elsewhere(r, "stack")),
    ("stack", "data", None, "mean", lambda r: r["campaign"] == "descriptor-free-2026-09-26" and r["experiment"] == "cell"
     and r["stack"] == r["aggressor"] and elsewhere(r, "arena")),
    ("arena", "descriptors", "sram3", "mean", lambda r: r["campaign"] == "arena-or-stack-2026-09-16"
     and r["descriptors"] == r["arena"] == "sram3" and r["stack"] != "sram3" and r["aggressor"] != "sram3"
     and elsewhere(r, "arena", "stack")),
    ("stack", "descriptors", "sram3", "mean", lambda r: r["campaign"] == "arena-or-stack-2026-09-16"
     and r["descriptors"] == r["stack"] == "sram3" and r["arena"] != "sram3" and r["aggressor"] != "sram3"
     and elsewhere(r, "arena", "stack")),
    ("runtime.state", "data", None, "bounded", lambda r: r["campaign"] == "paired-2026-09-19"
     and r["arena"] == r["stack"] == "sram1" and r["aggressor"] == "sram3"),
    ("runtime.state", "descriptors", "sram3", "bounded", lambda r: r["campaign"] == "closing-2026-09-19"
     and r["arena"] == r["stack"] == "sram1" and r["aggressor"] == "sram2" and r["descriptors"] == "sram3"),
]


def outwards(costs, basis):
    """the smallest and the largest cost rounded outwards to three decimals, with a bounded row starting at 0."""
    low = 0.0 if basis == "bounded" else math.floor(min(costs) * 1000) / 1000
    return low, math.ceil(max(costs) * 1000) / 1000


def derive(rows):
    """the filed form of each selection: the smallest and largest cost, rounded outwards to three decimals, with a bounded row starting at 0."""
    out = []
    for obj, endpoint, region, basis, pick in SELECTIONS:
        used = [r for r in rows if pick(r)]
        if not used:
            sys.exit("no point selected for %s x gpdma1.%s" % (obj, endpoint))
        for r in used:
            r["derives"] = True
        low, high = outwards([r["cost"] for r in used], basis)
        out.append({"object": obj, "endpoint": endpoint, "region": region, "basis": basis,
                    "minimum": low, "maximum": high, "cells": len(used),
                    "captures": sorted({r["capture"] for r in used}),
                    "campaign": used[0]["campaign"], "image_sha256": used[0]["image_sha256"],
                    "rates": sorted({r["xact_per_s"] for r in used})})
    return out


def filed(characterisation):
    """the gpdma1 rows of a parsed characterisation in the shape derive() returns, with a point value read as a range of one number and an unmeasured row carrying none."""
    out = []
    for c in characterisation.get("coefficient", []):
        if c["requester"] != "gpdma1":
            continue
        low, high = (c["value"], c["value"]) if "value" in c else (c.get("minimum"), c.get("maximum"))
        out.append({"object": c["object"], "endpoint": c["endpoint"], "region": c.get("region"),
                    "basis": c["basis"], "minimum": low, "maximum": high, "cells": c.get("cells")})
    return out


def row_for(ranges, obj, endpoint, region):
    for c in ranges:
        if c["object"] == obj and c["endpoint"] == endpoint and c["region"] in (None, region):
            return c if c["maximum"] is not None else None
    return None


def coverage(rows, ranges):
    """price every point the way the audit does: the sum, over the arena, the stack and runtime.state, of every row whose object shares a bank with the aggressor data or the descriptor page."""
    for r in rows:
        pairs = []
        for obj, region in (("arena", r["arena"]), ("stack", r["stack"]), ("runtime.state", STATE_REGION)):
            if region == r["aggressor"]:
                pairs.append((obj, "data", region))
            if region == r["descriptors"]:
                pairs.append((obj, "descriptors", region))
        found = [row_for(ranges, *p) for p in pairs]
        r["unpriced"] = [p for p, c in zip(pairs, found) if c is None]
        r["priced"] = bool(pairs) and not r["unpriced"]
        r["shared"] = bool(pairs)
        if r["priced"]:
            r["low_cyc"] = sum(c["minimum"] for c in found) * r["xacts"]
            r["high_cyc"] = sum(c["maximum"] for c in found) * r["xacts"]
    return rows


def above(rows):
    return [r for r in rows if r["priced"] and r["delta_cyc"] > r["high_cyc"]]


def main():
    if sys.argv[1:] == ["--refresh"]:
        refresh()
        return
    if sys.argv[1:]:
        sys.exit(__doc__)
    rows = cells()
    ranges = derive(rows)
    coverage(rows, ranges)
    print("derived ranges, cost per aggressor transaction in cycles")
    print("  %-34s %-6s %-7s %7s %7s %6s %9s  %-26s %s" %
          ("row", "region", "basis", "minimum", "maximum", "cells", "captures", "campaign", "image"))
    for c in ranges:
        rates = "%.1f to %.1f M xact/s" % (c["rates"][0] / 1e6, c["rates"][-1] / 1e6)
        print("  %-34s %-6s %-7s %7.3f %7.3f %6d %9d  %-26s %s  %s" %
              ("%s x gpdma1.%s" % (c["object"], c["endpoint"]), c["region"] or "any", c["basis"],
               c["minimum"], c["maximum"], c["cells"], len(c["captures"]), c["campaign"], c["image_sha256"][:8], rates))
    print()
    print("coverage per image, cycles of median delta against the priced range")
    print("  %-8s %6s %8s %6s %7s %7s %6s %6s %8s %9s %11s" %
          ("image", "points", "captures", "priced", "derives", "unused", "above", "below", "unpriced", "unshared", "worst_cyc"))
    for image in sorted({r["image_sha256"] for r in rows}) + [None]:
        sel = [r for r in rows if image is None or r["image_sha256"] == image]
        priced = [r for r in sel if r["priced"]]
        worst = max((r["delta_cyc"] - r["high_cyc"] for r in priced), default=float("nan"))
        print("  %-8s %6d %8d %6d %7d %7d %6d %6d %8d %9d %+11.0f" %
              ((image or "all")[:8], len(sel), len({r["capture"] for r in sel}), len(priced),
               sum(1 for r in priced if r.get("derives")), sum(1 for r in priced if not r.get("derives")),
               len(above(sel)), sum(1 for r in priced if r["delta_cyc"] < r["low_cyc"]),
               sum(1 for r in sel if r["shared"] and not r["priced"]), sum(1 for r in sel if not r["shared"]), worst))


if __name__ == "__main__":
    main()
