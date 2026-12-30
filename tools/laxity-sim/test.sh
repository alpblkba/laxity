#!/usr/bin/env bash
# build and exercise every checked-in scenario without a board or an STM32 SDK.
set -euo pipefail
cd "$(dirname "$0")/../.."

./tools/laxity-sim/build.sh >/dev/null
build/laxity-sim/bank_test
build/laxity-sim/part_test
build/laxity-sim/program_test tools/laxity-sim/programs
python3 tools/laxity-sim/record_test.py
python3 tools/laxity-sim/exam.py
python3 tools/laxity-sim/self_test.py

# the viewer embeds these streams, so a change to the simulator or the wire format that leaves one stale fails here rather than on somebody's screen.
fresh="$(mktemp -d)"
trap 'rm -rf "$fresh"' EXIT
for name in baseline same-region-contention cross-region-contention; do
    build/laxity-sim/laxity-sim --scenario "$name" --seed 1 --output "$fresh/$name.bin" >/dev/null
    if ! cmp -s "$fresh/$name.bin" "crates/laxity-tui/demo/$name.bin"; then
        echo "crates/laxity-tui/demo/$name.bin differs from a fresh run of $name; rewrite it with build/laxity-sim/laxity-sim --scenario $name --seed 1 --output crates/laxity-tui/demo/$name.bin" >&2
        exit 1
    fi
done
