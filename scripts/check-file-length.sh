#!/usr/bin/env bash
#
# AGENTS.md section 5: a file stays reviewable.
#
# Fails on any source file longer than MAX_LINES. Test files are counted too:
# a test module that needs its own file is still one responsibility per file,
# and the limit is what keeps it that way.
#
# The benchmarks are the one declared exception: each is a standalone binary
# with its own scenario, not library code a host links against, and they are
# left out here as they are from the published crates. The exception is stated
# in AGENTS.md rather than implied by this script.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

MAX_LINES="${MAX_LINES:-300}"

echo "Checking that no source file exceeds $MAX_LINES lines"

failed=0
while IFS= read -r -d '' file; do
    lines=$(wc -l < "$file")
    if (( lines > MAX_LINES )); then
        echo "$file: $lines lines"
        failed=1
    fi
done < <(find . -path ./target -prune -o -path './benchmarks' -prune -o \
    -name '*.rs' -print0)

if (( failed )); then
    echo "Split the file by responsibility, or move its tests next to what they test."
    exit 1
fi

echo "Every source file is within the limit"
