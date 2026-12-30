#!/usr/bin/env bash
# the path a clone takes with no board and no network, from a build to the paper's numbers, each step checked against what it should print.
set -uo pipefail
cd "$(dirname "$0")/.."

# the binary this tree builds, never one on PATH, so the steps check this checkout.
laxity=target/release/laxity
log=target/happy-path.log
scratch="$(mktemp -d "${TMPDIR:-/tmp}/laxity-happy-path.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
mkdir -p target
: > "$log"
passed=0
total=0

# one step: a heading, the command, its output, and PASS or FAIL against the exit code it should give and the text it should contain, which is a list split on |.
step() {
    local title="$1" expected="$2" want="$3" must="$4" shown="$5" command="$6"
    total=$((total + 1))
    local out="$scratch/step-$total.txt"
    printf '\n== step %d: %s\n$ %s\n' "$total" "$title" "$command" | tee -a "$log"
    bash -o pipefail -c "$command" > "$out" 2>&1
    local code=$?
    cat "$out" >> "$log"
    local lines
    lines=$(wc -l < "$out" | tr -d ' ')
    # a screen is shown whole, since a cut screen is the thing a reader cannot check, and any other output stops at 25 lines.
    if [ "$shown" = whole ] || [ "$lines" -le 25 ]; then
        cat "$out"
    else
        head -n 25 "$out"
        echo "... $((lines - 25)) more lines in $log"
    fi
    local missing=""
    if [ -n "$must" ]; then
        local text
        IFS='|' read -r -a texts <<< "$must"
        for text in "${texts[@]}"; do
            grep -qF -- "$text" "$out" || missing="$missing \"$text\""
        done
    fi
    if [ "$code" -eq "$want" ] && [ -z "$missing" ]; then
        passed=$((passed + 1))
        echo "PASS  $expected" | tee -a "$log"
    else
        echo "FAIL  expected $expected, got exit $code${missing:+ and no$missing}" | tee -a "$log"
    fi
}

step "build the host binary" "exit 0" 0 "" part \
    "cargo build --release -p laxity --locked"
step "build the simulator" "exit 0" 0 "" part \
    "./tools/laxity-sim/build.sh"
step "the bank model against the recorded read loop" "exit 0 and the exam passed" 0 "exam passed" part \
    "python3 tools/laxity-sim/exam.py"
step "a fresh simulator stream, read without the viewer" "exit 0 and at least one cell. line" 0 "cell." part \
    "build/laxity-sim/laxity-sim --scenario same-region-contention --seed 1 --output $scratch/stream.bin && $laxity summary $scratch/stream.bin"
step "the home screen as text" "exit 0 and the five entries" 0 "New session|Load capture|Audit|Help|Quit" whole \
    "$laxity tui --screen home"
step "a built-in demo on the telemetry screen" "exit 0" 0 "" whole \
    "$laxity tui --demo same-region-contention --screen telemetry"
step "the audit screen with no source" "exit 0 and both run-time objects" 0 "arena|stack" whole \
    "$laxity tui --screen audit"
step "the audit of laxity.toml" "exit 0" 0 "" part \
    "$laxity audit"
# the stack's sram3 candidate carries the emw3080 spi dma term, which is unmeasured, so no upper bound exists.
step "the deadline check" "exit 4" 4 "" part \
    "$laxity audit --check-deadline"
# with both objects in sram1 the inference state's 88 bytes still sit in sram3, where the data and descriptor terms price +256 cycles and the radio's receive buffer is unmeasured against them, so the reference has no upper bound here until that pair is measured.
step "the deadline check with both objects in sram1" "exit 4 and the one unpriced overlap" 4 "1 overlap carries no number|+256 cyc of priced cost" part \
    "$laxity audit --place arena=sram1 --place stack=sram1 --check-deadline"
step "the audit as TOML, read by the repository's own parser" "exit 0" 0 "" part \
    "$laxity audit --format toml | python3 -c 'import sys; sys.path.insert(0, \"tools\"); import laxity_toml; laxity_toml.loads(sys.stdin.read())'"
step "the paper's numbers" "exit 0" 0 "lxGap macros written:" part \
    "$laxity paper --out $scratch/paper && printf 'lxGap macros written: %s\n' \"\$(grep -rhoF '\\lxGap{' $scratch/paper | wc -l | tr -d ' ')\""

echo | tee -a "$log"
echo "$passed of $total steps passed" | tee -a "$log"
[ "$passed" -eq "$total" ]
