#!/usr/bin/env bash
# build the boardless target with the production telemetry implementation.
set -euo pipefail
cd "$(dirname "$0")/../.."

OUT="${1:-build/laxity-sim}"
# split into words on purpose, so that tools/testbed.sh can ask for the sanitizer.
FLAGS="${CFLAGS:--O2}"
mkdir -p "$OUT"

cc -std=c11 -Wall -Wextra -Werror $FLAGS \
   -Iinclude -Iplatform/host -Itools/laxity-sim \
   runtime/telemetry.c tools/laxity-sim/scenarios.c tools/laxity-sim/main.c \
   platform/host/bank.c platform/host/bank_read_loop.c \
   -o "$OUT/laxity-sim"

cc -std=c11 -Wall -Wextra -Werror $FLAGS -Iplatform/host \
   platform/host/bank.c platform/host/bank_read_loop.c platform/host/bank_synthetic.c tools/laxity-sim/bank_cells.c \
   -o "$OUT/bank_cells"

cc -std=c11 -Wall -Wextra -Werror $FLAGS -Iplatform/host \
   platform/host/bank.c platform/host/bank_read_loop.c tools/laxity-sim/bank_test.c \
   -o "$OUT/bank_test"

cc -std=c11 -Wall -Wextra -Werror $FLAGS -Iplatform/host -Iplatform/cortex-m33 -Iplatform/stm32u5 \
   platform/host/vboard.c platform/host/bank.c platform/host/bank_read_loop.c platform/host/bank_synthetic.c \
   platform/stm32u5/memory_map.c tools/laxity-sim/vboard_test.c \
   -o "$OUT/vboard_test"

cc -std=c11 -Wall -Wextra -Werror $FLAGS -Iinclude -Itools/laxity-sim -Iplatform/host -Iplatform/cortex-m33 -Iplatform/stm32u5 \
   runtime/telemetry.c platform/host/vboard.c platform/host/bank.c platform/host/bank_read_loop.c platform/stm32u5/memory_map.c \
   tools/laxity-sim/scenarios.c tools/laxity-sim/probe_monitor.c tools/laxity-sim/probe_test.c \
   -o "$OUT/probe_test"

cc -std=c11 -Wall -Wextra -Werror $FLAGS -Iinclude -Itools/laxity-sim -Iplatform/host -Iplatform/cortex-m33 -Iplatform/stm32u5 \
   runtime/telemetry.c platform/host/vboard.c platform/host/bank.c platform/host/bank_read_loop.c platform/stm32u5/memory_map.c \
   tools/laxity-sim/scenarios.c tools/laxity-sim/virtual_board.c \
   -o "$OUT/virtual_board"

echo "$OUT/laxity-sim"
