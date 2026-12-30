#!/usr/bin/env bash
# build the boardless target with the production telemetry implementation.
set -euo pipefail
cd "$(dirname "$0")/../.."

OUT="${1:-build/laxity-sim}"
# split into words on purpose, so that tools/testbed.sh can ask for the sanitizer.
FLAGS="${CFLAGS:--O2}"
mkdir -p "$OUT"
# the bank model with every part, and the virtual board around it.
BANK="platform/host/bank.c platform/host/bank_program.c platform/host/bank_read_loop.c platform/host/bank_synthetic.c platform/host/parts/*.c"
BOARD="$BANK platform/host/vboard.c"

build() {
    local name="$1"
    shift
    cc -std=c11 -Wall -Wextra -Werror $FLAGS -Iinclude -Itools/laxity-sim -Iplatform/host -Iplatform/cortex-m33 -Iplatform/stm32u5 \
       "$@" "tools/laxity-sim/$name.c" -o "$OUT/$name"
}

build main $BANK runtime/telemetry.c tools/laxity-sim/scenarios.c &
build bank_cells $BANK &
build bank_test $BANK &
build part_test $BANK &
build program_test $BANK &
build vboard_test $BOARD &
build probe_test $BOARD runtime/telemetry.c tools/laxity-sim/scenarios.c tools/laxity-sim/probe_monitor.c &
build virtual_board $BOARD runtime/telemetry.c tools/laxity-sim/scenarios.c &
for job in $(jobs -p); do wait "$job"; done
mv "$OUT/main" "$OUT/laxity-sim"

echo "$OUT/laxity-sim"
