#!/usr/bin/env python3
"""turn a raw capture directory into the results document.

the results document is generated and never edited by hand, so this is the only thing that
writes it. it reads the framed stream through tools/telemetry_parse.py rather than
reimplementing the format, and it refuses to emit an entry that is missing any of the metadata
a reported result has to carry instead of quietly writing a shorter row.

set LAXITY_RESULTS to write somewhere other than RESULTS.md at the repository root.

    ./tools/analyse.py [--allow-simulated] results/raw/<run> [more runs...]
"""

import argparse
import os
import pathlib

import telemetry_parse

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = pathlib.Path(os.environ.get("LAXITY_RESULTS", ROOT / "RESULTS.md"))

# the fields an entry must carry. the list lives here rather than in the results document, because this script rewrites that document from scratch on every run and would erase any rule stated there.
#
# image_sha256 is required and elf_sha256 is not. a clean rebuild of identical sources reorders .debug_str and shifts every section header after it, so the ELF hash names a file no rebuild recreates while the image hash names the bytes that ran. elf_sha256 is still recorded and reported, since it identifies the local build a run came from.
REQUIRED_BUILD = ("board", "opt", "sysclk_hz", "flash_latency", "voltage_scale", "image_sha256")


def cycles(n):
    return "%d cycle" % n if abs(n) == 1 else "%d cycles" % n


def read_kv(path):
    out = {}
    if path.exists():
        for line in path.read_text().splitlines():
            if "=" in line:
                key, _, value = line.partition("=")
                out[key.strip()] = value.strip()
    return out


# the audio half buffer, as the part actually fills it. the board support package is asked for 16 kHz and the MDF runs at 2857000/176 Hz, because the decimation ratio is an integer, and the fraction is kept rather than the rounded 16233 since rounding is fourteen cycles out at 160 MHz.
AUDIO_HALF_SAMPLES = 512
AUDIO_CLOCK_HZ = 2857000
AUDIO_DECIMATION = 176


def audio_loss(meta, records):
    """halves that should have completed over a capture against the halves the firmware folded.

    the firmware reports what it folded and nothing about what it missed, so the comparison is made
    here: between two consecutive records the elapsed cycles come from release_cyc and the halves
    that fit in them come from the period above, and the difference against the folded count is the
    loss. the first record of a capture has no predecessor and contributes nothing to either total.
    """
    if meta.get("version", 0) < 3:
        return None
    folded_total = 0
    expected_total = 0.0
    hz = meta.get("cyccnt_hz") or meta.get("clock_hz")
    if not hz:
        return None
    for before, after in zip(records, records[1:]):
        # both counters are unsigned and wrap, the cycle counter at 32 bits and the half count at 16.
        elapsed = (after["release_cyc"] - before["release_cyc"]) & 0xFFFFFFFF
        folded = (after["audio_halves"] - before["audio_halves"]) & 0xFFFF
        expected_total += elapsed * AUDIO_CLOCK_HZ / (hz * AUDIO_HALF_SAMPLES * AUDIO_DECIMATION)
        folded_total += folded
    if folded_total == 0:
        # a field nobody writes reads as every half lost, which is a statement about the firmware and not about the acquisition path, so it is named rather than reported as a loss.
        return {"folded": 0, "expected": expected_total, "lost": None}
    return {
        "folded": folded_total,
        "expected": expected_total,
        "lost": max(0.0, expected_total - folded_total),
    }


def entry(run_dir, allow_simulated=False):
    build = read_kv(run_dir / "build.txt")
    run = read_kv(run_dir / "run.txt")
    commit = (run_dir / "commit.txt").read_text().strip()
    dirty = [line for line in (run_dir / "dirty.txt").read_text().splitlines() if line.strip()]

    missing = [f for f in REQUIRED_BUILD if not build.get(f)]
    if missing:
        raise SystemExit("%s is missing %s, refusing to report it" % (run_dir, ", ".join(missing)))

    # the high byte of aggressor_idx is a footprint index on the arena cross path and a sweep point on the stress path, and nothing in the record says which path wrote it. every capture the stress path files carries a stress.txt, so one here would come out with sweep points labelled as footprints and a footprint trend drawn through rates. the two readers that hold the point table are named in the refusal.
    if (run_dir / "stress.txt").exists():
        raise SystemExit("%s is a stress path capture, whose aggressor columns are sweep points and "
                         "not footprints; read one capture with bench/sweeps/stress_stats.py and a "
                         "campaign with bench/sweeps/campaign_report.py" % run_dir)

    # the console can move the victim off inference, and the paired audio run is the one capture that files which key it sent. under t the records time a DMA transfer, so they are read for the audio count and for nothing that calls them inference. a capture with no audio.txt is read as the victim the firmware boots with, which is inference.
    victim_key = read_kv(run_dir / "audio.txt").get("console_key", "v")

    out, meta, placements, records = telemetry_parse.parse((run_dir / "telemetry.bin").read_bytes())
    if not meta:
        raise SystemExit("%s carries no header frame" % run_dir)
    simulated = meta.get("origin") == "simulated"
    if simulated and not allow_simulated:
        raise SystemExit(
            "%s carries simulated telemetry; pass --allow-simulated to report it" % run_dir
        )
    # no fallback to every record when none ran quiet, since the table built from these is headed as records with no aggressor running.
    quiet = [r for r in records if r["aggressor_idx"] == 0]
    stats = telemetry_parse.region_stats(placements, quiet)
    cells = telemetry_parse.cell_stats(placements, records)

    # a channel that failed to start is indistinguishable from a channel that caused no contention, so a cell that names an aggressor whose transfer count never moved is a broken run and is refused rather than reported as a null result.
    dead = ["%s under %s" % (a, g) for (a, g), st in cells.items()
            if g != "off" and not st["xfer_advanced"]]
    if dead:
        raise SystemExit("%s: the aggressor never advanced in %d cell(s): %s"
                         % (run_dir, len(dead), ", ".join(dead[:4])))

    lines = []
    lines.append("## %s" % run_dir.name)
    lines.append("")
    if dirty:
        # a run whose source is not in a commit cannot be reconstructed, so it is not evidence.
        # the rule is restated here, where someone reading a number will see it.
        lines.append("Provisional. `dirty.txt` carries %d paths, so the working tree that produced this "
                     "firmware is not in a commit and the run cannot be reconstructed from `%s` alone. "
                     "Commit, capture again, and regenerate to clear this." % (len(dirty), commit[:12]))
        lines.append("")

    # the image hash goes first because it is the one a rebuild reproduces. the ELF hash follows when the capture recorded one, since it still identifies the local build behind the run.
    ident = "image `%s`" % build["image_sha256"][:12]
    if build.get("elf_sha256"):
        ident += ", ELF `%s`" % build["elf_sha256"][:12]
    lines.append("%s, %s, SYSCLK %s Hz, %s, %s, ICACHE %s, commit `%s`, %s." % (
        build["board"], build["opt"], build["sysclk_hz"], build["flash_latency"],
        build["voltage_scale"], build.get("icache", "unknown"), commit[:12], ident))
    lines.append("")
    lines.append("Null probe on the same boot: reading the cycle counter costs %s cycles at median and "
                 "%s at p99, recording one result costs %s and %s, over N of %s. Every figure below "
                 "carries that overhead outside its measured window rather than inside it." % (
                     meta.get("null_read_median", "?"), meta.get("null_read_p99", "?"),
                     meta.get("null_push_median", "?"), meta.get("null_push_p99", "?"),
                     meta.get("null_n", "?")))
    lines.append("")
    lines.append("%s records over %s s, %s dropped, %s sequence gaps, %s frames rejected on CRC." % (
        out["records"], run.get("seconds", "?"), out["dropped"], out["gaps"], out["false_sync"]))
    lines.append("")
    audio = audio_loss(meta, records)
    if audio is None:
        pass
    elif audio["lost"] is None:
        lines.append("Audio half buffers: the folded count never advanced over this capture, so no "
                     "loss figure is formed. The record carries the count from telemetry version 3 "
                     "onward and a firmware that does not write it reads the same as one that lost "
                     "every half.")
        lines.append("")
    else:
        lines.append("Audio half buffers: %d folded against %.0f that fit in the elapsed cycles, so "
                     "%.0f were lost. The two completion flags are sticky and both are honoured in "
                     "one poll, so two halves completing between polls are both counted while a "
                     "third inside the same buffer period sets a bit that is already set, which "
                     "makes this a lower bound on loss. The first record of the capture has no "
                     "predecessor and is outside both totals."
                     % (audio["folded"], audio["expected"], audio["lost"]))
        lines.append("")

    if victim_key != "v":
        lines.append("The console sent `%s` before this capture, so its records time something other "
                     "than inference and no placement or contention table is formed from them."
                     % victim_key)
        lines.append("")
        return "\n".join(lines), simulated

    contended = sorted({g for (_, g) in cells if g != "off"})
    if contended:
        base = {a: st["median"] for (a, g), st in cells.items() if g == "off"}
        lines.append("Median inference cycles by arena placement and competing GPDMA1 traffic. "
                     "The aggressor is a memory to memory channel whose buffers sit in the named "
                     "region, so a row is one arena and a column is one source of bus traffic.")
        lines.append("")
        lines.append("| arena | uncontended | " + " | ".join(contended) + " |")
        lines.append("|---" * (len(contended) + 2) + "|")
        for arena in sorted(base):
            row = ["%d" % base[arena]]
            for g in contended:
                st = cells.get((arena, g))
                row.append("%d (%+d)" % (st["median"], st["median"] - base[arena]) if st else "")
            lines.append("| %s | %s |" % (arena, " | ".join(row)))
        lines.append("")
        # a capture whose aggressor never stopped has no uncontended median to measure an effect from.
        worst = max(((a, g, st["median"] - base[a]) for (a, g), st in cells.items()
                     if g != "off" and a in base), key=lambda t: t[2], default=None)
        if worst:
            lines.append("Every contended cell carried a GPDMA1 transfer count that advanced across "
                         "its records, so no cell here is a channel that failed to start. The largest "
                         "effect is %s under %s at %s above its own uncontended median."
                         % (worst[0], worst[1], cycles(worst[2])))
            lines.append("")

    if stats:
        lines.append("Placement on its own, from the records taken with no aggressor running.")
        lines.append("")
        lines.append("| label | arena | n | min | median | p99 | max | median delta |")
        lines.append("|---|---|---|---|---|---|---|---|")
        base = None
        for label, st in stats.items():
            if base is None:
                base = st["median"]
            note = " (control)" if st["control"] else ""
            lines.append("| %s%s | %s | %d | %d | %d | %d | %d | %+d |" % (
                label, note, st["arena_addr"], st["n"], st["min"], st["median"],
                st["p99"], st["max"], st["median"] - base))
        lines.append("")

    # a label name is the region name plus a suffix for a second identity of it, so grouping on the leading region name is what pairs a control with the label it shadows.
    def group(label):
        return label.rstrip("abcdefghijklmnopqrstuvwxyz'")

    controls, alts, control_floor = [], [], 0
    for label, st in stats.items():
        base_label = next((other for other in stats if other == group(label) and other != label), None)
        if base_label is None:
            continue
        delta = st["median"] - stats[base_label]["median"]
        p99d = st["p99"] - stats[base_label]["p99"]
        if st["control"]:
            controls.append((label, base_label, delta, p99d))
            control_floor = max(control_floor, abs(delta))
        elif st["alt_addr"]:
            alts.append((label, base_label, delta, p99d))

    for label, base_label, delta, p99d in controls:
        lines.append("Same buffer under two identities, %s against %s: median differs by %s "
                     "and p99 by %d. That is the noise floor any between region claim has to clear."
                     % (label, base_label, cycles(delta), p99d))
        lines.append("")
    for label, base_label, delta, p99d in alts:
        lines.append("Same region at a second address, %s at %s against %s at %s: median differs by "
                     "%s and p99 by %d, so a difference at this size belongs to the region "
                     "rather than to the address." % (
                         label, stats[label]["arena_addr"], base_label,
                         stats[base_label]["arena_addr"], cycles(delta), p99d))
        lines.append("")

    if contended:
        by_col = {}
        for (a, g), st in cells.items():
            if g != "off":
                by_col.setdefault(g, {})[a] = st["median"]
        # a column with one arena in it says nothing about where the arena sits, and a floor of zero from a control that never ran is not a floor.
        by_col = {g: col for g, col in by_col.items() if len(col) > 1}
        if by_col:
            widest = max(by_col.items(), key=lambda kv: max(kv[1].values()) - min(kv[1].values()))
            span = max(widest[1].values()) - min(widest[1].values())
            best = min(widest[1], key=widest[1].get)
            text = ("Under contention, where the arena sits changes median inference latency by "
                    "up to %s. The widest column is %s, where %s is the cheapest placement and "
                    "the most expensive costs that much more" % (cycles(span), widest[0], best))
            if controls:
                text += ", against a same buffer control that differs by %s." % cycles(control_floor)
            else:
                text += ". No same buffer control ran, so this figure has no noise floor beside it."
            lines.append(text)
            lines.append("")

        # the footprint axis, read from the cells where arena and aggressor share a region
        same = {}
        for (a, g), st in cells.items():
            if g != "off" and a[:4] == "SRAM" and a[4:].isdigit() and g.startswith("r%s-" % a[4:]):
                same.setdefault(g.split("-")[1], []).append(st["median"])
        if len(same) > 1:
            order = sorted(same, key=lambda k: int(k.rstrip("K")))
            trend = [int(sum(same[k]) / len(same[k])) for k in order]
            downward = trend[-1] < trend[0]
            text = ("Aggressor footprint moves the cost by %s across %s, and the direction is %s: %s."
                    % (cycles(max(trend) - min(trend)), " to ".join([order[0], order[-1]]),
                       "downward" if downward else "upward",
                       ", ".join("%s %d" % (k, v) for k, v in zip(order, trend))))
            # the block restart reading fits a cost that falls as the buffer grows and contradicts one that rises, so it is only stated beside the first.
            if downward:
                text += (" Smaller buffers restart the channel's block more often, so the per block "
                         "arbitration rather than the bandwidth is what the arena pays for.")
            lines.append(text)
            lines.append("")

    floor = max((abs(d) for _, _, d, _ in controls), default=0)
    primaries = {name: st for name, st in stats.items() if not st["control"] and not st["alt_addr"]}
    # the regions are named from the capture rather than assumed, since a capture that placed the arena in one region has no spread to report.
    if len(primaries) > 1:
        ref = min(st["median"] for st in primaries.values())
        spread = max(st["median"] for st in primaries.values()) - ref
        resolvable = "above" if spread > floor else "at or below"
        names = sorted(primaries)
        text = ("Isolated placement, for a %s byte arena with no aggressor running: moving it "
                "between %s and %s moves median inference latency by at most %s out of %d"
                % (list(placements.values())[0]["arena_size"], ", ".join(names[:-1]), names[-1],
                   cycles(spread), ref))
        if controls:
            text += (", which is %s the %s noise floor the same buffer control measures."
                     % (resolvable, cycles(floor)))
        else:
            text += ". No same buffer control ran, so this spread has no noise floor beside it."
        lines.append(text)
        lines.append("")
    return "\n".join(lines), simulated


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--allow-simulated", action="store_true")
    parser.add_argument("runs", nargs="+", metavar="RUN")
    args = parser.parse_args()

    entries = [entry(pathlib.Path(run), args.allow_simulated) for run in args.runs]
    body = ["# Results", ""]
    if any(simulated for _, simulated in entries):
        body.extend([
            "Simulated telemetry. This document contains host-generated input accepted with "
            "`--allow-simulated`; it is not evidence from the STM32 board.",
            "",
        ])
    body.extend([
        "Generated by `tools/analyse.py` from `results/raw/`. Do not edit by hand.",
        "",
    ])
    body.extend(text for text, _ in entries)
    OUT.write_text("\n".join(body).rstrip() + "\n")
    print("wrote %s" % OUT)


if __name__ == "__main__":
    main()
