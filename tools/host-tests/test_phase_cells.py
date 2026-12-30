#!/usr/bin/env python3
"""check how bench/sweeps/phase_cells.py assigns a trigger phase to a pass."""

import pathlib
import sys
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "bench" / "sweeps"))
import phase_cells


def record(seq, release, point):
    return {"seq": seq, "release_cyc": release, "aggressor_idx": point << 8 | (1 if point else 0), "exec_cyc": 1000 + seq}


class APassGetsThePhaseOfItsRelease(unittest.TestCase):
    PERIODS = [0, 3200, 1600]

    def phases(self, *records):
        return [(point, phase, restarted) for point, phase, _, restarted in phase_cells.phases(records, self.PERIODS)]

    def test_a_repeated_point_is_measured_from_the_pass_that_restarted_the_timer(self):
        # the second pass is 3200 * 1000 + 100 cycles after the first and the third another 3200 * 1000 + 100.
        self.assertEqual(self.phases(record(0, 0, 0), record(1, 5000, 1), record(2, 3205100, 1), record(3, 6405200, 1)),
                         [(1, 0, True), (1, 100, False), (1, 200, False)])

    def test_a_new_point_restarts_the_phase(self):
        self.assertEqual(self.phases(record(0, 0, 1), record(1, 77, 2), record(2, 99, 1)), [(2, 0, True), (1, 0, True)])

    def test_the_first_record_and_the_ones_after_a_gap_have_no_phase_until_the_point_changes(self):
        self.assertEqual(self.phases(record(0, 0, 1), record(1, 50, 1), record(2, 60, 2), record(4, 70, 2),
                                     record(5, 80, 2), record(6, 90, 1)),
                         [(2, 0, True), (1, 0, True)])

    def test_a_release_counter_that_wrapped_keeps_the_phase(self):
        self.assertEqual(self.phases(record(0, 0, 0), record(1, 2**32 - 100, 1), record(2, 50, 1)),
                         [(1, 0, True), (1, 150, False)])


if __name__ == "__main__":
    unittest.main(verbosity=2)
