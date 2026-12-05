#!/usr/bin/env python3
"""check the paper generator's renderers on plain data, without captures."""

import pathlib
import re
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import paper

# an audit document in the shape laxity audit --format toml writes, cut to what the paragraph reads.
AUDIT = {
    "inputs": {"audited_image": "0b78c30aa94b890080537f1ac45f8b7dd34fd7dc15ab78d68944aa252401b50a"},
    "object": [
        {"name": "arena", "placed": "run_time"},
        {"name": "stack", "placed": "run_time"},
    ],
    "candidate": [
        {"object": "arena", "region": "sram1", "declared": True, "contention": "no_requester", "unpriced": 0, "quiet": "priced", "quiet_cyc": 0},
        {"object": "arena", "region": "sram3", "declared": True, "contention": "priced", "contention_low": 3741, "contention_high": 3741, "unpriced": 0, "quiet": "priced", "quiet_cyc": 31},
        {"object": "arena", "region": "sram4", "declared": False, "contention": "no_requester", "unpriced": 0, "quiet": "unknown"},
        {"object": "stack", "region": "sram2", "declared": True, "contention": "no_requester", "unpriced": 0, "quiet": "priced", "quiet_cyc": 2},
        {"object": "stack", "region": "sram3", "declared": True, "contention": "priced", "contention_low": 3229, "unpriced": 1, "quiet": "priced", "quiet_cyc": 31},
    ],
    "diagnostic": [{"kind": "measured_on_another_image", "object": "arena"}],
}

CHARACTERISATION = {
    "resolution": "region",
    "coefficient": [
        {"object": "runtime.state", "requester": "gpdma1", "endpoint": "data", "basis": "bounded", "minimum": 0.0, "maximum": 0.001},
        {"object": "stack", "requester": "emw3080", "endpoint": "spi dma", "basis": "unmeasured"},
    ],
}


def rendered():
    """every string the renderers produce for the sample data, under every condition."""
    out = [paper.table("lr", ["cell", "value"], [["a_b", "1"]])]
    figure, data = paper.picture("fit-data", ["xlabel={x}"], [("arena", "only marks", "arena", ["x", "y"], [["0.0", "1.0"]])])
    out += [figure] + list(data.values())
    out += [paper.shared_bank_paragraph(n) for n in (0, 1, 2)]
    out += [paper.decomposition_paragraph(flag) for flag in (True, False)]
    out += [paper.provenance_paragraph(flag) for flag in (True, False)]
    out += [paper.audit_paragraph(AUDIT, [("emw3080", "spi dma")]), paper.audit_paragraph(AUDIT, [])]
    out += [paper.limitations_paragraph(CHARACTERISATION)]
    out += [paper.FIXED[name] for name in sorted(paper.FIXED)]
    macros = paper.Macros()
    macros.add("lxBandwidthBase", paper.gap("the control capture"), "measured, no capture found")
    out.append(macros.text())
    return out


class PaperTests(unittest.TestCase):
    def test_integers_take_thin_space_thousands_separators(self):
        self.assertEqual(paper.thin(5046524), "5\\,046\\,524")
        self.assertEqual(paper.thin(1000), "1\\,000")
        self.assertEqual(paper.thin(999), "999")
        self.assertEqual(paper.thin(0), "0")

    def test_macro_names_are_letters_only_and_defined_once(self):
        macros = paper.Macros()
        macros.add("lxClockMHz", "160", "declared, profiles/stm32u585.toml")
        for bad in ("lxGate1", "lx_Gate", "Gate", "lxGäte"):
            with self.assertRaises(ValueError):
                macros.add(bad, "1", "declared")
        with self.assertRaises(ValueError):
            macros.add("lxClockMHz", "160", "declared again")
        self.assertIn("\\newcommand{\\lxClockMHz}{160}", macros.text())
        self.assertEqual(paper.spell("sram3", upper=True), "SRAMThree")
        self.assertEqual(paper.spell("runtime.state"), "RuntimeState")

    def test_a_gap_is_defined_and_visible(self):
        macros = paper.Macros()
        macros.add("lxBandwidthBase", paper.gap("the control capture"), "measured, no capture found")
        text = macros.text()
        self.assertIn("\\providecommand{\\lxGap}[1]{\\textbf{[gap: #1]}}", text)
        self.assertIn("\\newcommand{\\lxBandwidthBase}{\\lxGap{the control capture}}", text)

    def test_a_table_puts_its_rows_between_the_three_rules(self):
        lines = paper.table("lr", ["cell", "value"], [["a", "1"], ["b", "2"]]).splitlines()
        top, mid, bottom = lines.index("\\toprule"), lines.index("\\midrule"), lines.index("\\bottomrule")
        self.assertEqual(lines[top + 1:mid], ["cell & value \\\\"])
        self.assertEqual(lines[mid + 1:bottom], ["a & 1 \\\\", "b & 2 \\\\"])

    def test_a_picture_names_only_the_data_files_it_wrote(self):
        figure, data = paper.picture("fit-data", ["xlabel={x}"], [
            ("arena", "only marks", "arena", ["x", "y"], [["0.0", "1.0"]]),
            ("stack", "only marks", "stack", ["x", "y"], [["2.0", "3.0"]]),
            ("empty", "only marks", None, ["x", "y"], []),
        ])
        named = re.findall(r"table \{generated/data/([^}]+)\}", figure)
        self.assertEqual(sorted(named), sorted(data))
        self.assertEqual(sorted(data), ["fit-data-arena.dat", "fit-data-stack.dat"])

    def test_the_bank_classes_follow_the_three_regions(self):
        for regions, want in [
            (("sram1", "sram1", "sram1"), "shared"),
            (("sram1", "sram2", "sram1"), "arena only"),
            (("sram1", "sram2", "sram2"), "stack only"),
            (("sram1", "sram2", "sram3"), "none"),
            ((3, 3, 3), "shared"),
        ]:
            self.assertEqual(paper.bank_class(*regions), want, regions)

    def test_a_capture_with_a_stress_txt_never_reaches_the_footprint_labels(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = pathlib.Path(tmp)
            run = base / "20260101T000000Z-stress-bw-sram3"
            run.mkdir()
            (run / "stress.txt").write_text("sweep=bw\n")
            (run / "telemetry.bin").write_bytes(b"")
            with patch.object(paper.telemetry_parse, "cell_stats", side_effect=AssertionError("reached the labels")):
                with self.assertRaises(ValueError):
                    paper.footprint_cells(paper.Inputs(base, base), run)

    def test_each_condition_chooses_the_sentence_the_appendix_gives(self):
        provisional = "come from working trees that were not committed, so these figures stay provisional until a capture from a committed tree repeats them."
        self.assertTrue(paper.shared_bank_paragraph(2).endswith("Both captures " + provisional))
        self.assertTrue(paper.shared_bank_paragraph(1).endswith("One of the two captures comes from a working tree that was not committed, so these figures stay provisional until a capture from a committed tree repeats them."))
        self.assertTrue(paper.shared_bank_paragraph(0).endswith("\\lxQuietSpreadAudio{} cycles on the two images."))
        self.assertTrue(paper.decomposition_paragraph(True).endswith("so two objects in one bank cost close to the sum of their separate terms."))
        self.assertTrue(paper.decomposition_paragraph(False).endswith("\\lxGap{gate 1 and the sum of gates 2 and 3 differ by more than the gate tolerance}"))
        self.assertTrue(paper.provenance_paragraph(False).endswith("The capture metadata records neither the flash wait states nor the voltage scaling range."))
        self.assertTrue(paper.provenance_paragraph(True).endswith("The builds ran with \\lxFlashWaitStates{} flash wait states in voltage scaling range \\lxVoltageRange{}."))
        unpriced = paper.audit_paragraph(AUDIT, [("emw3080", "spi dma")])
        self.assertIn("One declared overlap stays unpriced because \\texttt{emw3080 spi dma} has never been measured, so a candidate carrying it has no upper bound.", unpriced)
        self.assertIn("The arena costs \\lxAuditArenaSRAMThree{} cycles in SRAM3, and only its quiet charge in SRAM1.", unpriced)
        self.assertTrue(unpriced.endswith("the audit names both images beside each row."))
        two = paper.audit_paragraph(AUDIT, [("emw3080", "spi dma"), ("usart1", "rx")])
        self.assertIn("Two declared overlaps stay unpriced because \\texttt{emw3080 spi dma} and \\texttt{usart1 rx} have never been measured, so a candidate carrying them has no upper bound.", two)
        clean = dict(AUDIT, diagnostic=[])
        self.assertNotIn("unpriced", paper.audit_paragraph(clean, []))
        self.assertNotIn("another image", paper.audit_paragraph(clean, []))
        limits = paper.limitations_paragraph(CHARACTERISATION)
        self.assertTrue(limits.endswith("because the stride sweep on this platform came out flat."))
        self.assertNotIn("stride", paper.limitations_paragraph(dict(CHARACTERISATION, resolution="object")))

    def test_the_limitations_name_the_unmeasured_entries_before_the_bounded_ones(self):
        limits = paper.limitations_paragraph(CHARACTERISATION)
        self.assertLess(limits.index("has no measurement"), limits.index("is bounded between"), limits)

    def test_a_stress_capture_that_spans_a_reset_leaves_its_region_or_never_advances_is_refused(self):
        # the records telemetry_parse.parse would return, all at point 1 of an aggressor in sram3 with a transfer counter that moves.
        good = [{"seq": i, "aggressor_idx": (1 << 8) | 3, "exec_cyc": 100, "reserved": i} for i in range(4)]
        broken = {
            "reset": [dict(r, seq=s) for r, s in zip(good, (0, 1, 0, 1))],
            "region": good[:3] + [dict(good[3], aggressor_idx=(1 << 8) | 1)],
            "stalled": [dict(r, reserved=7) for r in good],
        }
        with tempfile.TemporaryDirectory() as tmp:
            base = pathlib.Path(tmp)
            run = base / "20260101T000000Z-stress-xact-sram3"
            run.mkdir()
            (run / "stress.txt").write_text("sweep=xact\naggressor_region=sram3\n")
            (run / "telemetry.bin").write_bytes(b"")
            with patch.object(paper.telemetry_parse, "parse", return_value=(None, None, None, good)):
                self.assertEqual(paper.point_medians(paper.Inputs(base, base), run), {1: 100})
            for name, records in sorted(broken.items()):
                with patch.object(paper.telemetry_parse, "parse", return_value=(None, None, None, records)):
                    with self.assertRaises(ValueError, msg=name):
                        paper.point_medians(paper.Inputs(base, base), run)

    def test_no_rendered_string_carries_a_double_hyphen_or_a_non_ascii_character(self):
        for text in rendered():
            self.assertNotIn("--", text)
            self.assertTrue(all(ord(c) < 128 for c in text), text)
            self.assertNotRegex(text, "[–—→]")


if __name__ == "__main__":
    unittest.main(verbosity=2)
