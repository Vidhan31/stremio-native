#!/usr/bin/env bash
# No-Qt-COPY-reloc link guard.
# Verifies that the executable has no R_X86_64_COPY relocations against Qt6
# symbols (which can happen when a TU is compiled with -fPIE instead of -fPIC).

set -euo pipefail

if [ "$#" -lt 1 ]; then
    echo "Usage: $0 <binary...>" >&2
    exit 1
fi

if ! command -v readelf >/dev/null 2>&1; then
    echo "ERROR: readelf not found; cannot verify relocations" >&2
    exit 1
fi

fail=0
for bin in "$@"; do
    if [ ! -f "$bin" ]; then
        echo "ERROR: binary not found: $bin" >&2
        fail=1
        continue
    fi
    matches="$(readelf -rW "$bin" 2>/dev/null | grep 'R_X86_64_COPY' | grep -E '@Qt_6|@Qt6' || true)"
    if [ -n "$matches" ]; then
        echo "ERROR: COPY relocation(s) against Qt symbols in $bin:" >&2
        echo "$matches" >&2
        fail=1
    fi
done

exit "$fail"
