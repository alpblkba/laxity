#!/usr/bin/env bash
# enforce the portability contract. intention is not a mechanism.
set -euo pipefail
cd "$(dirname "$0")/.."

# what runs on the board and on the host sees the headers in include/qos/, the C library and the headers beside it. a header of a vendor, of a platform or of the virtual board is none of those, whatever it is called.
GUARDED="runtime include/qos bench/kernels tools/laxity-sim/probe_monitor.c tools/laxity-sim/probe_monitor.h"
C_LIBRARY='<(assert|ctype|errno|float|inttypes|limits|math|stdalign|stdarg|stdatomic|stdbool|stddef|stdint|stdio|stdlib|string|time)\.h>'
fail=0

while IFS= read -r file; do
  while IFS= read -r include; do
    name=$(sed -nE 's/.*"([^"]*)".*/\1/p' <<<"$include")
    if grep -qE "$C_LIBRARY" <<<"$include"; then continue; fi
    case "$name" in
      *..*) ;;
      qos/*) [ -f "include/$name" ] && continue ;;
      */* | "") ;;
      *) [ -f "$(dirname "$file")/$name" ] && continue ;;
    esac
    echo "layering violation in $file: $include"; fail=1
  done < <(grep -E '^[[:space:]]*#[[:space:]]*include' "$file" || true)
done < <(find $GUARDED -type f -name '*.[ch]')

if [ "$fail" -ne 0 ]; then
  echo
  echo "the library includes qos/ headers and the C library, and what it needs from the thing it runs on is in include/qos/port.h."
fi

# the model and the virtual board know no part. a part name, with or without its stm32, a region name or an address in SRAM belongs into platform/host/parts/, and every file there adds its own name to the rule.
PARTS=$(for f in platform/host/parts/*.c; do basename "$f" .c; done | grep -v '^parts$' | sed 's/^stm32//' | paste -sd '|' -)
if hits=$(grep -niE "stm32|$PARTS|sram[0-9]|gpdma[0-9]|0x[23][0-9a-f]{7}" platform/host/*.[ch]); then
  echo "platform/host knows a part outside parts/:"; echo "$hits"; fail=1
fi

[ "$fail" -eq 0 ] || exit 1
echo "layering ok"
