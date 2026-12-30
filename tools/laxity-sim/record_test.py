#!/usr/bin/env python3
"""the recorded programs belong to the sources in the tree and take the cycles the board took, and recording them again gives the same files.

recording needs unicorn, capstone and arm-none-eabi-gcc, and that test is NOT_RUN without them. LAXITY_RECORD_PYTHON names the Python that has the two packages, and ~/.venvs/laxity-record/bin/python is tried without it.
"""

import hashlib
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import record

PYTHON = os.environ.get("LAXITY_RECORD_PYTHON", str(pathlib.Path("~/.venvs/laxity-record/bin/python").expanduser()))
# file: what the board took, in cycles. the figures of the loop are the medians of the quiet windows in results/raw/, 215,400 and 430,897 for the last two, less one and three periodic interrupts of 235 cycles.
BOARD_LOOPS = {"read_loop_1024x4": 53912, "read_loop_1024x8": 107741, "read_loop_16384x1": 215165, "read_loop_32768x1": 430192}
LOOP_TOLERANCE_CYC = 100
# the medians every capture carries in its header, and how far off the push may be.
BOARD_READ, BOARD_PUSH, PUSH_TOLERANCE = 14, 118, 0.10


def header(name):
    lines = (record.PROGRAMS / (name + ".txt")).read_text().split("\ncode\n")[0].splitlines()[1:]
    out = {}
    for line in lines:
        key, value = line.split(" ", 1)
        out.setdefault(key, []).append(value)
    return out


class RecordTests(unittest.TestCase):
    def test_the_programs_are_the_ones_the_recorder_knows_and_they_are_small(self):
        files = {p.stem: p.stat().st_size for p in record.PROGRAMS.iterdir()}
        self.assertEqual(set(files), set(record.RECORDINGS))
        self.assertLess(max(files.values()), record.LONGEST_FILE)

    def test_the_sources_have_not_changed_since(self):
        for name in record.RECORDINGS:
            for line in header(name)["source"]:
                digest, source = line.split(" ", 1)
                with self.subTest(program=name, source=source):
                    self.assertEqual(hashlib.sha256((record.ROOT / source).read_bytes()).hexdigest(), digest, "record it again with tools/laxity-sim/record.py")

    def test_they_take_the_cycles_the_board_took(self):
        print("%-34s %9s %9s" % ("cycles alone", "board", "recorded"))
        for name, board in BOARD_LOOPS.items():
            cycles = int(header(name)["cycles"][0])
            print("%-34s %9d %9d" % (name, board, cycles))
            with self.subTest(program=name):
                self.assertLessEqual(abs(cycles - board), LOOP_TOLERANCE_CYC)
        n, read, _, push, _ = map(int, header("null_probe")["returned"][0].split())
        print("%-34s %9d %9d" % ("null probe, two counter reads", BOARD_READ, read))
        print("%-34s %9d %9d" % ("null probe, one push into the ring", BOARD_PUSH, push))
        worst = max(abs(int(header(name)["cycles"][0]) - board) for name, board in BOARD_LOOPS.items())
        print("recorded programs against the board: loops within %d cycles, two counter reads %d against %d, one push %d against %d" % (worst, read, BOARD_READ, push, BOARD_PUSH))
        self.assertEqual(read, BOARD_READ)
        self.assertLessEqual(abs(push - BOARD_PUSH), BOARD_PUSH * PUSH_TOLERANCE)

    def test_a_source_under_backend_is_refused(self):
        for source in ("backend/stedgeai/network.c", "bench/../backend/x.c"):
            with self.assertRaises(SystemExit) as refused:
                record.build([source], "f", "-O0", pathlib.Path("/nowhere"))
            self.assertIn("ST's network", str(refused.exception))

    def test_recording_again_gives_the_same_files(self):
        missing = [t for t in (record.GCC, "arm-none-eabi-objcopy") if shutil.which(t) is None]
        if subprocess.run([PYTHON, "-c", "import unicorn, capstone"], capture_output=True).returncode if shutil.which(PYTHON) else True:
            missing.append("Python with unicorn and capstone at %s" % PYTHON)
        if not missing:
            compiler = subprocess.run([record.GCC, "--version"], capture_output=True, text=True, check=True).stdout.splitlines()[0]
            if compiler != header("telemetry_push")["compiler"][0]:
                missing.append("compiler of the recordings, this one is %s" % compiler)
        if missing:
            print("recording the programs again: NOT_RUN, no %s" % " and no ".join(missing))
            self.skipTest("no " + " and no ".join(missing))
        with tempfile.TemporaryDirectory() as temp:
            done = subprocess.run([PYTHON, str(HERE / "record.py"), "--into", temp], capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stderr)
            different = [n for n in record.RECORDINGS if (pathlib.Path(temp) / (n + ".txt")).read_bytes() != (record.PROGRAMS / (n + ".txt")).read_bytes()]
        print("recording the programs again: %s, %d programs" % ("DIFFERENT " + " ".join(different) if different else "same", len(record.RECORDINGS)))
        self.assertEqual(different, [])


if __name__ == "__main__":
    unittest.main()
