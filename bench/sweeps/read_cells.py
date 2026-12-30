#!/usr/bin/env python3
"""tabulate every recorded point of the read loop victim, which is the victim whose access sequence is known exactly, so that tools/laxity-sim can be tested against them.

    ./bench/sweeps/read_cells.py --refresh   rewrite read_cells.tsv from results/raw/
    ./bench/sweeps/read_cells.py             print the counts from read_cells.tsv

read_cells.tsv is tracked because results/raw/ is not. one row is one point of one capture, and the points of the four dma_only captures time one block with no victim. the two contamination captures ran a second DMA channel throughout, whose block, period and region are in the columns that start with second. a period of 0 is a channel with no trigger, and a period of armed is a channel waiting for a trigger that never comes.
"""

import csv
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "bench" / "sweeps"))
import campaign_report
from coefficient_ranges import CLOCK_HZ

CELLS = ROOT / "bench" / "sweeps" / "read_cells.tsv"
FIRMWARE = ROOT / "firmware" / "stm32u585" / "Src" / "app_threadx.c"
COLUMNS = ["capture", "campaign", "experiment", "image_sha256", "victim", "buffer", "stack", "aggressor", "descriptors",
           "sweep", "point", "xacts_per_block", "width", "channels", "period_cyc", "second_xacts_per_block",
           "second_period_cyc", "second_region", "loads", "records", "off_median_cyc", "median_cyc", "p99_cyc"]
# these images print neither region. the campaign note INTERFERENCE-CAMPAIGN-2026-09-15.md places the thread stack in the ThreadX byte pool at 0x200575e8, and the descriptor nodes were static objects in bss, so both sat in SRAM3. the second image is the first one with a console key added.
IMAGES_WITHOUT_REGIONS = ("2c4fc0ed", "3add03df")
# what the contamination captures held on GPDMA1 channel 1, which is gpdma_m2m at its largest footprint of 16 KiB in words, with no trigger and in the aggressor region.
SECOND_XACTS = 4096
# no capture of that image has every channel off, so its quiet window is the 107986 cycles the same campaign note reports for the read loop with the second channel stopped, measured on the other image.
QUIET_CYC = 107986


def sweep_table(text):
    """sweep name to its points, each as (channels, transactions per block, trigger period in cycles, bytes per transaction), read from the table the firmware runs."""
    table = text[text.index("laxity_sweeps[LAXITY_SWEEPS] = {"):]
    table = table[:table.index("\n};")]
    out = {}
    for name, count, body in re.findall(r'\{ "(\w+)", (\d+), \{(.*?\}),?\s*\} \}', table, re.S):
        points = []
        # a sweep of no points still holds one empty initialiser, so the count decides.
        for channels, width, block, _stride, hz in re.findall(
                r"\{\s*(\d+)u,\s*(\d+)u,\s*(\d+)u,\s*(\d+)u,\s*(\w+)\s*\}", body)[:int(count)]:
            if hz == "QOS_STRESS_TRIGGER_ARMED":
                period = "armed"
            else:
                hz = int(hz.rstrip("u"))
                if hz and CLOCK_HZ % hz:
                    sys.exit("%s: %d Hz is not a whole number of cycles" % (name, hz))
                period = CLOCK_HZ // hz if hz else 0
            points.append((int(channels), int(block) // int(width), period, int(width)))
        out[name] = points
    return out


def wanted(run_dir):
    kv = campaign_report.read_kv(run_dir / "stress.txt")
    return (kv.get("victim") in ("read_loop", "dma_only") and "campaign" in kv and "void" not in kv and kv.get("sweep") != "none")


def refresh():
    shapes = sweep_table(FIRMWARE.read_text())
    dirs = [d for d in sorted((ROOT / "results" / "raw").iterdir()) if d.is_dir() and wanted(d)]
    rows = []
    for cap in campaign_report.captures(dirs):
        kv = cap["kv"]
        if cap["restarts"] or cap["wrong_region"]:
            sys.exit("%s: spans a reset or disagrees with its own region" % cap["dir"])
        build = campaign_report.read_kv(ROOT / "results" / "raw" / cap["dir"] / "build.txt")
        if int(build.get("sysclk_hz", 0)) != CLOCK_HZ:
            sys.exit("%s: sysclk_hz is %s, and the periods assume %d" % (cap["dir"], build.get("sysclk_hz"), CLOCK_HZ))
        image = build.get("image_sha256", "")
        if image.startswith(IMAGES_WITHOUT_REGIONS):
            stack = descriptors = "sram3"
        else:
            regions = [re.search(r"\b%s=(\d)" % key, kv.get("status_line", "")) for key in ("stack", "desc")]
            if None in regions:
                sys.exit("%s: no stack= or desc= in the status line" % cap["dir"])
            stack, descriptors = ("sram" + m.group(1) for m in regions)
        timed = kv["victim"] == "dma_only"
        contaminated = kv["experiment"] == "contamination"
        second = [SECOND_XACTS, 0, kv["aggressor_region"]] if contaminated else ["", "", ""]
        for r in cap["rows"]:
            # the point with the swept channel off still has the second one running, so it is a point of its own there.
            if r["point"] == 0 and not contaminated:
                continue
            channels, xacts, period, width = shapes[kv["sweep"]][r["point"] - 1] if r["point"] else (0, 0, 0, 4)
            rows.append([cap["dir"], kv["campaign"], kv["experiment"], image, kv["victim"], kv["victim_region"], stack,
                         kv["aggressor_region"], descriptors, kv["sweep"], r["point"], xacts, width, channels, period,
                         *second, 0 if timed else kv["loads_per_window"], r["n"],
                         "" if timed else QUIET_CYC if contaminated else cap["base"],
                         r["median"], r["p99"]])
    with CELLS.open("w", newline="") as f:
        out = csv.writer(f, delimiter="\t", lineterminator="\n")
        out.writerow(COLUMNS)
        out.writerows(rows)
    print("wrote %d points to %s" % (len(rows), CELLS.relative_to(ROOT)))


def cells(path=CELLS):
    with path.open(newline="") as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    for r in rows:
        for key in ("point", "xacts_per_block", "width", "channels", "loads", "records"):
            r[key] = int(r[key])
        r["median_cyc"], r["p99_cyc"] = float(r["median_cyc"]), float(r["p99_cyc"])
        r["armed"] = r["period_cyc"] == "armed"
        r["period_cyc"] = None if r["armed"] else int(r["period_cyc"])
        r["has_second"] = bool(r["second_region"])
        if r["has_second"]:
            r["second_xacts_per_block"], r["second_period_cyc"] = int(r["second_xacts_per_block"]), int(r["second_period_cyc"])
        if r["victim"] == "read_loop":
            r["off_median_cyc"] = float(r["off_median_cyc"])
            r["delta_cyc"] = r["median_cyc"] - r["off_median_cyc"]
    return rows


def traffic(rows):
    """the points where the stress channels alone moved data beside the read loop."""
    return [r for r in rows if r["victim"] == "read_loop" and not r["armed"] and not r["has_second"]]


def two_channels(rows):
    """the points where a second channel ran beside the read loop throughout."""
    return [r for r in rows if r["has_second"]]


def overlap(r):
    """which of the victim's objects share a bank with the aggressor's data, or failing that whether the descriptor page does."""
    buffer, stack = r["buffer"] == r["aggressor"], r["stack"] == r["aggressor"]
    if buffer or stack:
        return "both" if buffer and stack else "buffer" if buffer else "stack"
    return "descriptors" if r["descriptors"] in (r["buffer"], r["stack"]) else "none"


def main():
    if sys.argv[1:] == ["--refresh"]:
        refresh()
        return
    if sys.argv[1:]:
        sys.exit(__doc__)
    rows = cells()
    moving = traffic(rows)
    kinds = [overlap(r) for r in moving]
    print("%d points from %d captures: %d with traffic, %d with a second channel, %d armed, %d timing one DMA block" % (
        len(rows), len({r["capture"] for r in rows}), len(moving), len(two_channels(rows)), sum(r["armed"] for r in rows),
        sum(r["victim"] == "dma_only" for r in rows)))
    print("data shares a bank in %d (stack %d, buffer %d, both %d), only the descriptor page in %d, nothing in %d" % (
        len(kinds) - kinds.count("descriptors") - kinds.count("none"), kinds.count("stack"), kinds.count("buffer"),
        kinds.count("both"), kinds.count("descriptors"), kinds.count("none")))


if __name__ == "__main__":
    main()
