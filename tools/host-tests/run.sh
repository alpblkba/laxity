#!/usr/bin/env bash
# build and run the host checks, then feed the streams they produce to the parser.
#
# the parser is a second implementation of the wire format in another language, so running it over a stream the C side produced is what tests the format rather than one implementation's agreement with itself.
set -euo pipefail
cd "$(dirname "$0")/../.."

OUT="${TMPDIR:-/tmp}/laxity-host-tests"
rm -rf "$OUT"
mkdir -p "$OUT"

cc -std=c11 -Wall -Wextra -Werror -O1 \
   -Iinclude -Iplatform/cortex-m33 \
   runtime/telemetry.c platform/cortex-m33/counters_dwt.c tools/host-tests/telemetry_test.c \
   -o "$OUT/telemetry_test"

"$OUT/telemetry_test" "$OUT"

fail=0
# the parser writes one key=value per line. reading it into a variable rather than piping into grep -q keeps the whole stream consumed, which is the false negative that form once produced.
expect() {
  local out="$1" key="$2" want="$3" got
  got=$(printf '%s\n' "$out" | sed -n "s|^${key}=||p")
  if [ "$got" != "$want" ]; then
    echo "FAIL $key=$got, expected $want"
    fail=1
  fi
}

good=$(python3 tools/telemetry_parse.py "$OUT/stream.bin" --csv "$OUT/stream.csv")
expect "$good" version 3
expect "$good" clock_hz 160000000
expect "$good" cyccnt_hz 159999450
expect "$good" stall_available 1
# the counters were measured to exist and nothing fills stall_cyc from them yet, so a stream that claimed both would be describing a measurement this build does not make.
expect "$good" stall_populated 0
expect "$good" record_size 32
expect "$good" n_regions 4
expect "$good" null_push_median 118
expect "$good" null_n 128
# the placement table has to survive the round trip as bytes, since the analysis reads the arena address out of the capture rather than out of the build it came from.
expect "$good" region.SRAM2.arena_addr 0x20030000
expect "$good" region.SRAM1cx.control 1
expect "$good" region.SRAM1.n 12
expect "$good" region.SRAM3.n 8
# the aggressor axis has to split one placement into two cells, and the transfer count has to advance only in the cell that carried an aggressor.
expect "$good" cell.SRAM1.r2-4K.xfer_advanced 1
expect "$good" cell.SRAM1.off.xfer_advanced 0
# the same placement appears in two cells, eight records with an aggressor and four without
expect "$good" cell.SRAM1.r2-4K.n 8
expect "$good" cell.SRAM1.off.n 4
expect "$good" header_frames 2
expect "$good" batch_frames 2
expect "$good" records 36
expect "$good" dropped 4
expect "$good" gaps 1
expect "$good" wrapped 4
expect "$good" records_before_header 0
# three status lines carry the magic "LX" and none of them survives the CRC, which is the resync the mixed stream depends on rather than an incidental property of this data.
expect "$good" false_sync 3

# one byte of the first header payload is flipped, so that frame must fail its CRC and the batch behind it must be reported as records that arrived without a header rather than parsed.
bad=$(python3 tools/telemetry_parse.py "$OUT/corrupt.bin")
expect "$bad" header_frames 1
expect "$bad" records 4
expect "$bad" records_before_header 32
expect "$bad" false_sync 4

# the folded half count sits at offset 26, which was a pad until the format's third version, so the C side writes a climbing value and the parser's own CSV is read back for it. neither side is trusted alone: this is the only check that crosses the wire for that field.
halves=$(awk -F, 'NR>1 {print $10}' "$OUT/stream.csv" | sort -n | uniq | tr '\n' ' ')
case "$halves" in
  *7000*7031*) ;;
  *) echo "FAIL audio_halves read back as: $halves"; fail=1 ;;
esac

lines=$(wc -l < "$OUT/stream.csv")
[ "$lines" -eq 37 ] || { echo "FAIL csv had $lines lines, expected 37"; fail=1; }

# the Rust reader is a third implementation of the format, and a version gate moved in one reader and not the other used to surface only on a capture. both readers read both streams and have to agree on the records they accepted and on the frames that failed their CRC.
for stream in stream corrupt; do
  py=$(python3 tools/telemetry_parse.py "$OUT/$stream.bin")
  rs=$(cargo run -q -p laxity --locked -- tui --file "$OUT/$stream.bin" --headless)
  for key in records crc_rejections; do
    expect "$rs" "$key" "$(printf '%s\n' "$py" | sed -n "s|^${key}=||p")"
  done
done

# laxity summary prints the Rust reader's view of the lines the parser prints, so both read the C writer's streams and every simulator scenario and have to agree line for line, apart from the cell label the helper maps back.
cargo build -q -p laxity --locked
./tools/laxity-sim/build.sh "$OUT/sim" >/dev/null
for scenario in scenarios/*.lxs; do
  name=$(basename "$scenario" .lxs)
  "$OUT/sim/laxity-sim" --scenario "$name" --seed 1 --output "$OUT/sim/$name.bin" >/dev/null 2>&1
done
for stream in "$OUT/stream.bin" "$OUT/corrupt.bin" "$OUT"/sim/*.bin; do
  python3 tools/host-tests/summary_matches_parser.py "$stream" "${CARGO_TARGET_DIR:-target}/debug/laxity" || fail=1
done

[ "$fail" -eq 0 ] && echo "parser ok" || { echo "parser checks failed"; exit 1; }

python3 tools/host-tests/test_toml.py
python3 tools/host-tests/test_audio_loss.py
python3 tools/host-tests/test_paper.py
python3 tools/host-tests/test_coefficient_ranges.py
python3 tools/host-tests/test_read_cells.py
python3 tools/host-tests/test_phase_cells.py
python3 tools/host-tests/test_bank_scenario.py
python3 tools/host-tests/test_capture_refusal.py
python3 tools/host-tests/test_parts.py
# closed_loop.py reads its driver from the default build directory, not from the one above.
./tools/laxity-sim/build.sh >/dev/null
python3 tools/laxity-sim/closed_loop.py
# the audit's checks moved to crates/laxity-core and crates/laxity-audit when the Python audit was removed, so they run under cargo test --workspace rather than here.
