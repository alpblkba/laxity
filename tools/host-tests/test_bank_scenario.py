#!/usr/bin/env python3
"""read the bank model's records back through both telemetry readers and compare them with the windows the exam computes for the same cells."""

import os
import pathlib
import re
import statistics
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / "tools" / "laxity-sim"))
import exam
import read_cells
import telemetry_parse

SCENARIO = ROOT / "scenarios" / "read-loop-banks.lxs"


class TheBankScenarioCarriesTheModelsWindows(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        out = pathlib.Path(cls.temp.name)
        subprocess.run([str(ROOT / "tools/laxity-sim/build.sh"), str(out)], check=True, capture_output=True)
        cls.sim, cls.stream = out / "laxity-sim", out / "stream.bin"
        exam.BIN = out / "bank_cells"
        subprocess.run([str(cls.sim), "--scenario", str(SCENARIO), "--output", str(cls.stream)], check=True, capture_output=True)
        table = read_cells.sweep_table(read_cells.FIRMWARE.read_text())
        cls.shapes = list(table.items())
        cls.cells = []
        for buffer, stack, target, descriptors, sweep, point in re.findall(
                r"^bank \d+ (\d) (\d) ([1-4]) (\d) (\d) (\d)$", SCENARIO.read_text(), re.M):
            channels, xacts, period, width = cls.shapes[int(sweep)][1][int(point) - 1]
            cls.cells.append({"buffer": buffer, "stack": stack, "aggressor": target, "descriptors": descriptors, "point": int(point),
                              "channels": channels, "xacts_per_block": xacts, "width": width, "period_cyc": period, "loads": 8192})

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def test_the_simulator_runs_the_firmwares_sweeps(self):
        copy = read_cells.sweep_table((ROOT / "tools/laxity-sim/scenarios.c").read_text())
        self.assertEqual(list(copy.items()), self.shapes)
        self.assertEqual(len(copy), 8)

    def test_both_readers_find_the_medians_the_exam_computes(self):
        _, meta, _, records = telemetry_parse.parse(self.stream.read_bytes())
        self.assertEqual(meta["origin"], "simulated")
        summary = subprocess.run(["cargo", "run", "-q", "-p", "laxity", "--locked", "--", "summary", str(self.stream)],
                                 cwd=ROOT, check=True, capture_output=True, text=True).stdout
        medians = dict(re.findall(r"^cell\.(\S+)\.median=(\d+)$", summary, re.M))
        self.assertEqual(len(self.cells), 15)
        for cell, (off, on) in zip(self.cells, exam.phase_windows(self.cells)):
            with self.subTest(buffer=cell["buffer"], point=cell["point"]):
                mine = [r["exec_cyc"] for r in records if r["region_id"] == int(cell["buffer"]) and
                        r["aggressor_idx"] == cell["point"] << 8 | int(cell["aggressor"])]
                got = telemetry_parse.median(mine)
                self.assertLessEqual(abs(got - statistics.mean(on)), max(on) - min(on))
                self.assertLess(off, got)
                rust = [int(v) for k, v in medians.items() if k.startswith("SRAM%s." % cell["buffer"]) and int(v) == got]
                self.assertEqual(len(rust), 1, (got, medians))
        for region in (1, 2, 3):
            quiet = {r["exec_cyc"] for r in records if r["region_id"] == region and r["aggressor_idx"] == 0}
            self.assertEqual(quiet, {off})

    def test_a_target_without_a_point_and_a_point_the_sweep_lacks_are_refused(self):
        header = SCENARIO.read_text().split("bank ")[0]
        for bad in ("bank 1 1 1 1 4 0 0", "bank 1 1 1 0 4 0 1", "bank 1 1 1 1 4 0 6", "bank 1 1 1 1 4 8 1", "bank 1 0 1 1 4 0 1",
                    "bank 1 1 1 5 4 0 1", "bank 0 1 1 1 4 0 1"):
            with self.subTest(bad):
                path = pathlib.Path(self.temp.name) / "bad.lxs"
                path.write_text(header + bad + "\n")
                out = pathlib.Path(self.temp.name) / "bad.bin"
                done = subprocess.run([str(self.sim), "--scenario", str(path), "--output", str(out)], capture_output=True)
                self.assertEqual(done.returncode, 1)
                os.unlink(out)


if __name__ == "__main__":
    unittest.main(verbosity=2)
