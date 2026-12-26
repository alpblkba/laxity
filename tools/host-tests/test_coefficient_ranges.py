#!/usr/bin/env python3
"""check the filed contention coefficients against bench/sweeps/cells.tsv, which needs no capture on disk."""

import pathlib
import sys
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / "bench" / "sweeps"))
import coefficient_ranges
import laxity_toml

CHARACTERISATION = ROOT / "profiles" / "stm32u585.characterisation.toml"


class FiledRangesMatchTheCaptures(unittest.TestCase):
    def setUp(self):
        self.rows = coefficient_ranges.cells()
        self.derived = coefficient_ranges.derive(self.rows)
        self.filed = coefficient_ranges.filed(laxity_toml.loads(CHARACTERISATION.read_text()))

    def test_every_filed_range_is_the_one_the_captures_give(self):
        # a number that stays in the file after the method beside it would give another one is the failure this catches, as 0.146 and 0.106 did for three months.
        for want in self.derived:
            name = "%s x gpdma1.%s in %s" % (want["object"], want["endpoint"], want["region"] or "any region")
            with self.subTest(name):
                got = coefficient_ranges.row_for(self.filed, want["object"], want["endpoint"], want["region"] or "sram3")
                self.assertIsNotNone(got, "%s is not filed with a number" % name)
                self.assertEqual(got["region"], want["region"], name)
                self.assertEqual(got["basis"], want["basis"], name)
                self.assertEqual((round(got["minimum"], 3), round(got["maximum"], 3)), (want["minimum"], want["maximum"]), name)
                if want["basis"] == "mean":
                    self.assertEqual(got["cells"], want["cells"], name)

    def test_no_priced_point_costs_more_than_the_high_end_of_the_file(self):
        coefficient_ranges.coverage(self.rows, self.filed)
        over = coefficient_ranges.above(self.rows)
        if over:
            worst = max(over, key=lambda r: r["delta_cyc"] - r["high_cyc"])
            self.fail("%d of %d priced points cost more than the file says, the worst %s point %s by %.0f cycles" % (
                len(over), sum(r["priced"] for r in self.rows), worst["capture"], worst["point"],
                worst["delta_cyc"] - worst["high_cyc"]))


if __name__ == "__main__":
    unittest.main(verbosity=2)
