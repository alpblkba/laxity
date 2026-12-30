#!/usr/bin/env python3
"""the region table of the STM32U585 exists in the firmware, in its profile and in its part file, and every other part has the last two. no two of them may differ."""

import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import laxity_toml

PROFILES = ROOT / "profiles"
PRINTER = r"""
#include "memory_map.h"
#include "part.h"
#include <stdio.h>
static void print(const char *whose, const qos_mem_region_t *r, unsigned count)
{
    for (unsigned i = 0u; i < count; ++i) {
        printf("region\t%s\t%u\t%s\t%u\t%u\t%s\t%u\n", whose, r[i].id, r[i].name, (unsigned)r[i].base, (unsigned)r[i].size, r[i].domain, r[i].activation_target);
    }
}
int main(void)
{
    print("firmware", qos_mem_regions, qos_mem_region_count);
    for (unsigned i = 0u; i < vb_part_count; ++i) {
        printf("part\t%s\t%u\t%u\n", vb_parts[i]->id, (unsigned)vb_parts[i]->clock_hz, vb_parts[i]->bank.controllers);
        print(vb_parts[i]->id, vb_parts[i]->regions, vb_parts[i]->bank.banks);
    }
    return 0;
}
"""


class PartTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.regions, cls.parts = {}, {}
        with tempfile.TemporaryDirectory() as temp:
            out = pathlib.Path(temp) / "print"
            subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", *("-I%s" % (ROOT / d) for d in ("include", "platform/host", "platform/stm32u5")),
                            "-x", "c", "-", str(ROOT / "platform/stm32u5/memory_map.c"), *map(str, (ROOT / "platform/host/parts").glob("*.c")),
                            "-o", str(out)], input=PRINTER, text=True, check=True)
            printed = subprocess.run([str(out)], capture_output=True, text=True, check=True).stdout
        for line in printed.splitlines():
            kind, whose, *rest = line.split("\t")
            if kind == "part":
                cls.parts[whose] = tuple(map(int, rest))
            else:
                number, name, base, size, domain, target = rest
                cls.regions.setdefault(whose, []).append((int(number), name, int(base), int(size), domain, target == "1"))

    def profile(self, part):
        return laxity_toml.loads((PROFILES / (part + ".toml")).read_text())

    def test_the_firmware_and_the_part_file_agree(self):
        self.assertEqual(self.regions["firmware"], self.regions["stm32u585"])

    def test_every_part_file_agrees_with_its_profile(self):
        self.assertGreaterEqual(len(self.parts), 2)
        for part, (clock_hz, controllers) in self.parts.items():
            with self.subTest(part=part):
                profile = self.profile(part)
                self.assertEqual(profile["device"]["id"], part)
                self.assertEqual(profile["device"]["clock_hz"], clock_hz)
                self.assertEqual(sum(r["kind"] == "dma" for r in profile["requesters"]), controllers)
                self.assertEqual([(r["qos_id"], r["label"], r["start"], r["size"], r.get("logical_domain", ""),
                                   r.get("metadata", {}).get("activation_target") == "true") for r in profile["memory_regions"]], self.regions[part])

    def test_every_profile_of_a_real_part_has_a_part_file(self):
        real = {p.name.removesuffix(".toml") for p in PROFILES.glob("stm32*.toml") if p.name.count(".") == 1}
        self.assertEqual(real, set(self.parts))


if __name__ == "__main__":
    unittest.main()
