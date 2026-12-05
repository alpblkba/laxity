#!/usr/bin/env bash
set -euo pipefail

DIAGRAM_DIR="$(cd "$(dirname "$0")" && pwd)"
CONFIG="$DIAGRAM_DIR/config/alpblkba.json"
OUT_DIR="$DIAGRAM_DIR/generated"
FORMAT=svg
EXTRA=()

if [ "${1:-}" = "--paper" ]; then
    shift
    CONFIG="$DIAGRAM_DIR/config/paper.json"
    OUT_DIR="$(cd "$DIAGRAM_DIR/../.." && pwd)/paper/generated/diagrams"
    FORMAT=pdf
    EXTRA=(--pdfFit)
    # the other diagrams predate the Rust audit, so only these two go into the paper unless others are named.
    if [ "$#" -eq 0 ]; then
        set -- cost-model audit-flow
    fi
fi

if [ "$#" -eq 0 ]; then
    set -- "$DIAGRAM_DIR"/src/*.mmd
fi

mkdir -p "$OUT_DIR"
for diagram_source in "$@"; do
    if [[ "$diagram_source" != */* ]]; then
        diagram_source="$DIAGRAM_DIR/src/${diagram_source%.mmd}.mmd"
    fi
    "$DIAGRAM_DIR/node_modules/.bin/mmdc" \
        --input "$diagram_source" \
        --output "$OUT_DIR/$(basename "$diagram_source" .mmd).$FORMAT" \
        --configFile "$CONFIG" --backgroundColor white ${EXTRA[@]+"${EXTRA[@]}"}
done
