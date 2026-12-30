#!/usr/bin/env python3
"""check bench/sweeps/read_cells.tsv, which needs no capture on disk."""

import collections
import pathlib
import sys
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "bench" / "sweeps"))
import campaign_report
import read_cells
from coefficient_ranges import CLOCK_HZ


class TheTableHoldsTheRecordedPoints(unittest.TestCase):
    def setUp(self):
        self.rows = read_cells.cells()

    def test_the_counts_are_the_ones_the_captures_hold(self):
        moving = read_cells.traffic(self.rows)
        self.assertEqual((len(self.rows), len({r["capture"] for r in self.rows})), (259, 57))
        self.assertEqual(len(read_cells.two_channels(self.rows)), 12)
        self.assertEqual((len(moving), sum(r["armed"] for r in self.rows),
                          sum(r["victim"] == "dma_only" for r in self.rows)), (226, 5, 16))
        self.assertEqual(collections.Counter(read_cells.overlap(r) for r in moving),
                         {"stack": 74, "buffer": 34, "both": 14, "descriptors": 66, "none": 38})

    def test_every_rate_follows_from_the_block_the_channels_and_the_period(self):
        # the rates in campaign_report are a second copy of the sweep table, written by hand, so a shape read wrongly from the firmware disagrees with it.
        for r in self.rows:
            if r["point"] == 0:
                continue
            with self.subTest(capture=r["capture"], point=r["point"]):
                want_xacts = campaign_report.RATES[r["sweep"]][r["point"]][1]
                want_blocks = campaign_report.BLOCKS[r["sweep"]][r["point"]]
                if not r["period_cyc"]:
                    self.assertEqual((want_xacts, want_blocks), (0, 0))
                    continue
                blocks = r["channels"] * CLOCK_HZ // r["period_cyc"]
                self.assertEqual((blocks * r["xacts_per_block"], blocks), (want_xacts, want_blocks))

    def test_the_second_channel_ran_in_two_regions_and_cost_what_the_campaign_note_says(self):
        rows = read_cells.two_channels(self.rows)
        self.assertEqual({(r["second_region"], r["aggressor"], r["second_xacts_per_block"], r["second_period_cyc"]) for r in rows},
                         {("sram1", "sram1", 4096, 0), ("sram3", "sram3", 4096, 0)})
        self.assertEqual({r["second_region"]: [r2["delta_cyc"] for r2 in rows if r2["second_region"] == r["second_region"]] for r in rows},
                         {"sram1": [15355, 15594, 15759, 16157, 16788, 17031], "sram3": [28944, 31085, 33184, 37608, 42238, 42237]})


if __name__ == "__main__":
    unittest.main(verbosity=2)
