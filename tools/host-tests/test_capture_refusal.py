#!/usr/bin/env python3
"""tools/stm32/capture.sh refuses a pseudo terminal, which is what the virtual board is behind, so a SIMULATED stream cannot become a capture.

the script runs in a copy of its directory with no build beside it, so whatever it does here happens outside results/raw/.
"""
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

STM32 = pathlib.Path(__file__).resolve().parents[1] / "stm32"


@unittest.skipUnless(sys.platform == "darwin", "capture.sh sets the port with the stty of macOS")
class CaptureRefusalTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = pathlib.Path(temp.name)
        shutil.copytree(STM32, self.root / "tools" / "stm32")
        # the script looks for one before it looks at the port, and this machine may have none.
        (self.root / "bin").mkdir()
        (self.root / "bin" / "timeout").symlink_to("/usr/bin/false")

    def capture(self, port):
        env = {**os.environ, "LAXITY_PORT": str(port), "PATH": "%s:%s" % (self.root / "bin", os.environ["PATH"])}
        env.pop("LAXITY_BUILD", None)
        done = subprocess.run([str(self.root / "tools" / "stm32" / "capture.sh"), "refused", "1"], env=env, capture_output=True, text=True, timeout=30)
        self.assertNotEqual(done.returncode, 0)
        self.assertFalse((self.root / "results").exists())
        return done.stderr

    def test_a_pseudo_terminal_is_refused_by_name_and_through_a_link(self):
        ours, theirs = os.openpty()
        self.addCleanup(os.close, ours)
        self.addCleanup(os.close, theirs)
        link = self.root / "port"
        link.symlink_to(os.ttyname(theirs))
        for port in (os.ttyname(theirs), link):
            self.assertIn("is a pseudo terminal", self.capture(port))

    def test_another_character_device_passes_on_to_the_next_check(self):
        self.assertIn("no build at", self.capture("/dev/null"))


if __name__ == "__main__":
    unittest.main()
