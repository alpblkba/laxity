#!/usr/bin/env python3
"""drive the virtual board through the host tools that talk to a real one, and compare its status lines with the firmware's.

    ./tools/laxity-sim/virtual_board_test.py    needs build/laxity-sim/virtual_board, and builds the laxity binary it runs

no device is opened: every port here is a pseudo terminal that build/laxity-sim/virtual_board made.
"""

import collections
import concurrent.futures
import os
import pathlib
import re
import select
import subprocess
import sys
import tempfile
import time
import tty
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import telemetry_parse

BIN = ROOT / "build" / "laxity-sim" / "virtual_board"
FIRMWARE = ROOT / "firmware" / "stm32u585" / "Src" / "app_threadx.c"
LAXITY = ROOT / os.environ.get("CARGO_TARGET_DIR", "target") / "debug" / "laxity"
FIELD = re.compile(r"([A-Za-z]\w*)=")
QUIET_CYC, TICK_CYC = 107520, 235


def firmware_lines():
    """first word of every status line to its field names, out of the format strings of the exporter."""
    source = FIRMWARE.read_text()
    source = source[source.index("static VOID laxity_export_entry("):]
    out = {}
    for call in re.findall(r"laxity_say\(line, snprintf\(line, sizeof line,(.*?)\)\);", source, re.S):
        code = re.sub(r"^\s*//.*$", "", call, flags=re.M)
        # the format is the run of string literals the arguments open with.
        text = "".join(re.findall(r'"((?:[^"\\]|\\.)*)"', re.match(r'\s*(?:"(?:[^"\\]|\\.)*"\s*)+', code).group(0)))
        # a build without the network prints a line with no fields in place of the net line.
        if FIELD.search(text):
            out[text.split()[0]] = FIELD.findall(text)
    return out


class Board:
    """one virtual board, and its port opened by hand where a test reads it without the host tools."""

    def __enter__(self):
        self.process = subprocess.Popen([str(BIN)], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        self.path = self.process.stdout.readline().strip()
        self.fd = None
        self.seen = b""
        return self

    def __exit__(self, *_):
        if self.fd is not None:
            os.close(self.fd)
        self.process.kill()
        self.process.wait()
        self.process.stdout.close()

    def open(self):
        self.fd = os.open(self.path, os.O_RDWR | os.O_NOCTTY)
        tty.setraw(self.fd)

    def read_for(self, seconds):
        end = time.monotonic() + seconds
        while (left := end - time.monotonic()) > 0:
            if select.select([self.fd], [], [], left)[0]:
                self.seen += os.read(self.fd, 65536)

    def press(self, keys):
        """send the keys, and return the first whole set of status lines that was printed after them, as first word to line."""
        os.write(self.fd, keys.encode())
        # a key per 10 ms tick, and a pass that starts the new round.
        self.read_for(0.1 + 0.02 * len(keys))
        self.seen = b""
        while b"\ntelemetry v" not in self.seen or b"infer " not in self.seen.split(b"\ntelemetry v")[-2]:
            if self.process.poll() is not None:
                raise AssertionError("the virtual board ended with exit %d" % self.process.returncode)
            self.read_for(0.1)
        text = self.seen.decode("latin1")
        return {m.group(1): m.group(0) for m in re.finditer(r"(infer|placement|stress|sensors|net|telemetry) [^\r\n]*(?=\r\n)", text)}

    def laxity(self, *args, **kwargs):
        return subprocess.run([str(LAXITY), *args], env={**os.environ, "LAXITY_PORT": self.path}, capture_output=True, text=True, timeout=60, **kwargs)


def fields(line):
    return dict(re.findall(r"([A-Za-z]\w*)=(\S+)", line))


class VirtualBoardTests(unittest.TestCase):
    def test_the_status_lines_have_the_firmwares_fields(self):
        want = firmware_lines()
        self.assertEqual(list(want), ["infer", "placement", "stress", "sensors", "net", "telemetry"])
        with Board() as board:
            board.open()
            lines = board.press("")
        self.assertEqual({name: FIELD.findall(line) for name, line in lines.items()}, want)
        self.assertIn("SIMULATED", lines["infer"])
        self.assertNotIn("MATCH", " ".join(lines.values()))

    def test_every_key_it_honours_changes_its_field(self):
        # one board for each group, side by side, since a set of status lines takes a second.
        honoured = [
            [("0", "sweep", "bw"), ("1", "sweep", "xact"), ("2", "sweep", "chan"), ("3", "sweep", "stride")],
            [("4", "sweep", "sat"), ("5", "sweep", "low"), ("6", "sweep", "dmat"), ("o", "sweep", "none")],
            [("a", "region", "1"), ("b", "region", "2"), ("c", "region", "3"), ("d", "region", "4"), ("a", "region", "1")],
            [("M", "m2m", "1"), ("N", "m2m", "0"), ("k", "stack", "2"), ("n", "stack", "3"), ("j", "stack", "1")],
            [("P", "desc", "1"), ("Q", "desc", "2"), ("R", "desc", "3"), ("S", "desc", "4")],
            [("Y", "vregion", "2"), ("Z", "vregion", "3"), ("X", "vregion", "1"), ("l", "vloads", "4096"), ("L", "vloads", "8192")],
            [(chr(ord("A") + i), "vwords", str(256 << i)) for i in range(4)],
            [(chr(ord("E") + i), "vwords", str(4096 << i)) for i in range(4)],
        ]

        def answers(group):
            with Board() as board:
                board.open()
                return [(key, field, fields(board.press(key)["stress"])[field].split("(")[0]) for key, field, _ in group]

        with concurrent.futures.ThreadPoolExecutor(len(honoured)) as pool:
            self.assertEqual(list(pool.map(answers, honoured)), honoured)

    def test_a_key_it_cannot_honour_changes_nothing(self):
        steady = ("victim", "m2m", "stack", "arena", "desc", "vregion", "vwords", "vpasses", "vloads", "sweep", "region")
        with Board() as board:
            board.open()
            before = board.press("oMbYk")
            after = board.press("vit789pfghmqWe?")
            self.assertEqual({f: fields(before["stress"])[f] for f in steady}, {f: fields(after["stress"])[f] for f in steady})
            self.assertEqual(before["placement"], after["placement"])
            self.assertEqual(before["net"], after["net"])
            # the held channel has no buffers in SRAM4, in either order.
            self.assertEqual(fields(board.press("Md")["stress"])["region"], "3")
            self.assertEqual(fields(board.press("NdM")["stress"])["m2m"], "0")

    def test_the_console_confirms_what_the_board_honours(self):
        with Board() as board:
            done = board.laxity("console", "roXaSC")
            self.assertEqual(done.returncode, 0, done.stderr)
            done = board.laxity("console", "k0bP", "--allow-reset")
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertIn("stack=2", done.stdout)

    def test_the_console_reports_the_inference_as_not_confirmed(self):
        with Board() as board:
            done = board.laxity("console", "v")
            self.assertNotEqual(done.returncode, 0)
            self.assertIn("nothing is armed", done.stderr)
            self.assertIn("victim=read", done.stderr)

    def test_the_viewer_shows_a_live_session_of_simulated_records(self):
        with Board() as board, tempfile.TemporaryDirectory() as temp:
            record = pathlib.Path(temp) / "live.bin"
            done = board.laxity("tui", "--serial", board.path, "--headless", "--duration", "4", "--record", str(record), cwd=temp)
            self.assertEqual(done.returncode, 0, done.stderr)
            counters = dict(line.split("=", 1) for line in done.stdout.splitlines() if "=" in line)
            self.assertGreater(int(counters["records"]), 150)
            _, meta, _, rows = telemetry_parse.parse(record.read_bytes())
        self.assertEqual(meta["origin"], "simulated")
        # 50 passes a second, with room for a busy machine.
        self.assertLess(len(rows), 250)
        quiet = collections.Counter(r["exec_cyc"] for r in rows if r["aggressor_idx"] == 0)
        self.assertLessEqual(set(quiet), {QUIET_CYC, QUIET_CYC + TICK_CYC})
        self.assertGreater(len({r["aggressor_idx"] for r in rows}), 4)


if __name__ == "__main__":
    subprocess.run(["cargo", "build", "-q", "-p", "laxity", "--locked"], cwd=ROOT, check=True)
    unittest.main()
