#!/usr/bin/env bash
# run everything that stands in for the board, and end with what it can answer, what it cannot, and the evidence for each line.
#
#   ./tools/testbed.sh
#
# the list at the end is read out of the logs of the parts, so a line whose part did not run says NOT_RUN with the reason and carries no figure. it exits 1 when a part fails, or when a part that ran did not print the result its line needs.
set -uo pipefail
cd "$(dirname "$0")/.."

logs=build/testbed
rm -rf "$logs"
mkdir -p "$logs"
failed=0

# one part: a name, the command it cannot run without, and the command. what it prints goes to its log, and its state to the file beside it.
part() {
    local name="$1" needs="$2" command="$3" start code
    if ! command -v "$needs" >/dev/null; then
        echo "NOT_RUN $needs is not on PATH" > "$logs/$name.state"
        return
    fi
    start=$SECONDS
    bash -c "$command" > "$logs/$name.log" 2>&1
    code=$?
    if [ "$code" -eq 0 ]; then
        echo "PASS in $((SECONDS - start)) s" > "$logs/$name.state"
    else
        echo "FAIL with exit $code, see $logs/$name.log" > "$logs/$name.state"
    fi
}

state() { cut -d' ' -f1 "$logs/$1.state"; }

# the parts below run side by side, so what they share is built first. the virtual board's test and the closed loop find the laxity binary up to date.
part build cc "./tools/laxity-sim/build.sh && CFLAGS='-O1 -g -fsanitize=undefined -fno-sanitize-recover=all' ./tools/laxity-sim/build.sh $logs/sanitized"
part laxity cargo "cargo build -p laxity --locked"

units="$logs/sanitized/bank_test && $logs/sanitized/part_test && $logs/sanitized/program_test tools/laxity-sim/programs && $logs/sanitized/vboard_test"
# the parts the model knows, one line each with the captures behind it and what its file borrows.
[ "$(state build)" = PASS ] && build/laxity-sim/probe_test --parts > "$logs/parts.list" || : > "$logs/parts.list"
ids="$(cut -f1 "$logs/parts.list")"
probes="$(for id in $ids; do echo "probe_$id"; done)"
names="units record exam closed_loop $probes port refusal"
if [ "$(state build)" = PASS ]; then
    part units cc "$units" &
    part record python3 "python3 tools/laxity-sim/record_test.py" &
    part exam python3 "python3 tools/laxity-sim/exam.py" &
    for id in $ids; do part "probe_$id" cc "build/laxity-sim/probe_test $id tools/laxity-sim/programs" & done
    if [ "$(state laxity)" = PASS ]; then
        part closed_loop python3 "python3 tools/laxity-sim/closed_loop.py" &
        part port python3 "python3 tools/laxity-sim/virtual_board_test.py" &
    else
        echo "NOT_RUN there is no laxity binary: $(cat "$logs/laxity.state")" | tee "$logs/closed_loop.state" > "$logs/port.state"
    fi
else
    for name in units record exam closed_loop port; do echo "NOT_RUN the build did not pass" > "$logs/$name.state"; done
fi
if [ "$(uname)" = Darwin ]; then
    part refusal python3 "python3 tools/host-tests/test_capture_refusal.py" &
else
    echo "NOT_RUN capture.sh only runs on macOS" > "$logs/refusal.state"
fi
wait

echo "parts"
for name in build laxity $names; do
    printf '  %-16s %s\n' "$name" "$(cat "$logs/$name.state")"
    if [ "$(state "$name")" = FAIL ]; then
        failed=1
        tail -n 8 "$logs/$name.log" | sed 's/^/      /'
    fi
done

# one line of the list: what to call it when its part passed, the part, the evidence, and a sed expression that turns that part's result line into the sentence.
line() {
    local word="$1" name="$2" evidence="$3" expression="$4" text
    if [ "$(state "$name")" = NOT_RUN ]; then
        printf '  %-8s %-23s %s\n' NOT_RUN "$evidence" "the part $name: $(cut -d' ' -f2- "$logs/$name.state")"
        return
    fi
    text="$(sed -nE "s~$expression~p" "$logs/$name.log" | head -n 1)"
    if [ -z "$text" ]; then
        printf '  %-8s %-23s %s\n' FAIL "$evidence" "the part $name did not print the result this line reads"
        failed=1
    else
        [ "$(state "$name")" = PASS ] || word=FAIL
        # a check inside a part that could not run says so in its result line.
        case "$text" in *NOT_RUN*) word=NOT_RUN ;; esac
        printf '  %-8s %-23s %s\n' "$word" "$evidence" "$text"
    fi
}

captures="recorded captures"
stream="a synthetic stream"
model="the model's word alone"

echo
echo "what this testbed can answer, every simulated figure being SIMULATED"
line PASS exam "the firmware image" '^read loop table against the ELF: (.*)$~whether the model runs the instructions of the read loop: \1'
line PASS exam "$captures" '^  data shares a bank +([0-9]+) +([0-9.]+%) +([0-9.]+%) +([0-9.]+%)$~what DMA data costs the read loop in the bank of its stack or buffer: \1 points, off by \2 at the median and \4 at worst'
line PASS exam "$captures" '^the ([0-9]+) other points: ([0-9]+) within ([0-9.]+%).*~what a second channel adds in the same bank: \2 of \1 points within \3'
line PASS exam "$stream" '^  worst of the ([0-9]+) points that count: ([0-9.]+%)$~what the descriptor page alone costs a victim like the inference: \1 points against the captures, off by \2 at worst'
line PASS units "$captures" '^SIMULATED quiet read loop: ([0-9.]+%) of ([0-9]+) windows miss the periodic interrupt, ([0-9.]+%) of ([0-9]+) recorded ones$~how often a window misses the periodic interrupt: \1 of \2, and \3 of \4 recorded ones'
line PASS units "$stream" '^SIMULATED synthetic streams at ([0-9]+ kHz): .* spread ([0-9]+) cycles .* and ([0-9]+) with it running$~what restarting the trigger timer does to the windows at \1: they spread \2 cycles in place of \3'
line PASS record "$captures" '^recorded programs against the board: (.*)$~whether a program recorded from compiled code takes the cycles the board took: \1'
line PASS record "the compiler here" '^[.s]*recording the programs again: (.*)$~whether the recorded programs are what the compiler makes: \1'
line PASS exam "$captures" '^  the recorded loop +([0-9]+) +([0-9.]+%) +([0-9.]+%) +([0-9.]+%)$~what DMA data costs the recorded read loop: \1 points, off by \2 at the median and \4 at worst'
line PASS units "$model" '^  peripheral to memory +([0-9.]+) at .* cycles ([0-9.]+) at .*~what a peripheral that writes one word per request costs the read loop: at most \1 cycles per word in the bank of its stack and \2 in that of its buffer'
line PASS exam "$captures" '^  every point with one channel swept +([0-9]+) +([0-9.]+%) +([0-9.]+%) +([0-9.]+%)$~how long a window of the read loop is beside one channel: \1 points, off by \2 of the window at the median and \4 at worst'
for id in $ids; do
    line PASS "probe_$id" "$model" '^probe on ([^:]*): missed ([0-9]+) of ([0-9]+) faults, false reports ([0-9]+) in ([0-9]+) clean windows$~whether runtime code sees a fault within two windows on \1: \2 of \3 missed, and \4 false reports in \5 clean windows'
    line PASS "probe_$id" "$model" '^SIMULATED one push into the ring on ([^:]*): ([0-9]+) cycles on a quiet bank, and (beside .* every [0-9]+) ([0-9]+) at the median and ([0-9]+) at worst.*~what one push into the ring costs on \1: \2 cycles on a quiet bank, and \3 cycles \4 at the median and \5 at worst'
done
first="probe_$(echo "$ids" | head -n 1)"
line PASS "$first" "$model" '^SIMULATED link down on [^:]*: the ring refused ([0-9]+) records and the next header says ([0-9]+)$~whether the production ring reports what it drops: \1 refused and \2 reported'
line PASS closed_loop "$model" '^([0-9]+) cases: ([0-9]+) cost more than the audit.s high end.*~whether the audit bounds a placement at the points of the sweep: \2 of \1 cost more than its high end'
line PASS port "$model" '^Ran ([0-9]+) tests in .*~whether laxity console and the viewer work against the port: \1 tests'

echo
echo "what it cannot answer"
line LIMIT exam "$stream" '^SIMULATED cost of the descriptor page alone, on synthetic streams that are (not the inference), .*~what the inference costs: every stream here is \1, whose access sequence is not modelled'
line LIMIT exam "$captures" '^  only the descriptor page shares a bank +([0-9]+) +([0-9.]+%) +([0-9.]+%) +([0-9.]+%)$~what one block of the descriptor page alone costs the read loop: \1 points, off by \2 of a cost of a few cycles at the median and \4 at worst'
line LIMIT exam "$captures" '^  nothing shares a bank, ([0-9]+) points: measured ([0-9]+ to [0-9]+) cycles, SIMULATED ([0-9]+) to .*~what traffic in another bank costs: the board measured \2 cycles on \1 points and the model gives \3'
line LIMIT exam "$stream" '^  (stack|arena|both), ([0-9]+ kHz) .* worst +([0-9.]+%)  a known miss$~the descriptor page beside the \1 at \2: off by \3, a known miss'
line LIMIT closed_loop "$model" '^[0-9]+ harder cases, SIMULATED: ([0-9]+) cost more than the audit.s high end, in ([0-9]+) of ([0-9]+) groups$~where else the audit bounds a placement: \1 cases in \2 of \3 groups cost more than its high end, listed as KNOWN_ABOVE'
line LIMIT closed_loop "$model" '^the worst costs ([0-9.]+) times the high end, and ([0-9.]+) times among .*~how far above it they are: \1 times at worst, and \2 for blocks as long as a recorded one'
line LIMIT closed_loop "$model" '^  no capture has a block shorter than ([0-9]+) transactions, .*~whether that holds on the board for short blocks: no capture has one below \1 transactions'
line LIMIT "$first" "$model" '^  channel at twice its rate +missed ([0-9]+) of ([0-9]+), ([0-9]+) of them known$~whether a channel past the rate it can hold was sped up: \1 of \2 runs missed, \3 of them known'

echo
echo "what stands behind each part"
while IFS=$'\t' read -r id behind borrowed; do
    if [ "$behind" = - ]; then
        printf '  %-10s %-10s nothing was recorded on it. %s\n' UNMEASURED "$id" "$borrowed"
    else
        printf '  %-10s %-10s %s\n' MEASURED "$id" "$behind"
    fi
done < "$logs/parts.list"

echo
if [ "$failed" -eq 0 ]; then echo "testbed passed in $SECONDS s"; else echo "testbed FAILED in $SECONDS s"; fi
exit "$failed"
