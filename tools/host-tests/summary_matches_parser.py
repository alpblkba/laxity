#!/usr/bin/env python3
"""check that laxity summary prints what tools/telemetry_parse.py prints for one stream.

    python3 tools/host-tests/summary_matches_parser.py STREAM LAXITY

the two are independent readers of one wire format. the one difference allowed is the cell label, which the parser turns into a footprint size and the summary leaves as the raw high byte, so the parser's label is mapped back to that index before the lines are compared.
"""

import collections
import pathlib
import re
import subprocess
import sys

TOOLS = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import telemetry_parse

CELL = re.compile(r"^cell\.(.+)\.r(\d+)-(\d+K|\d+)\.([a-z0-9_]+=.*)$")


def relabel(line):
    match = CELL.match(line)
    if not match:
        return line
    arena, region, size, rest = match.groups()
    # the inverse of aggressor_of(): a size in K came out of FOOTPRINT_BYTES, and a bare number is an index past its end.
    if size.endswith("K"):
        index = telemetry_parse.FOOTPRINT_BYTES.index(int(size[:-1]) * 1024)
    else:
        index = int(size)
    return "cell.%s.r%s-i%d.%s" % (arena, region, index, rest)


def main():
    stream, binary = sys.argv[1], sys.argv[2]
    parser = subprocess.run([sys.executable, str(TOOLS / "telemetry_parse.py"), stream],
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
    summary = subprocess.run([binary, "summary", stream],
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True)
    want = collections.Counter(relabel(line) for line in parser.stdout.splitlines())
    got = collections.Counter(summary.stdout.splitlines())
    fail = 0
    for line in sorted((want - got).elements()):
        print("FAIL %s: telemetry_parse.py printed %s" % (stream, line))
        fail = 1
    for line in sorted((got - want).elements()):
        print("FAIL %s: laxity summary printed   %s" % (stream, line))
        fail = 1
    if parser.returncode != summary.returncode:
        print("FAIL %s: telemetry_parse.py exited %d and laxity summary %d"
              % (stream, parser.returncode, summary.returncode))
        fail = 1
    return fail


if __name__ == "__main__":
    sys.exit(main())
