#!/usr/bin/env bash
#
# AGENTS.md section 16: add a CI check for duplicated code where a tool is
# available.
#
# `jscpd` reports exact clones of at least MIN_LINES lines and MIN_TOKENS tokens
# in Rust sources, and fails when the duplicated share of the workspace passes
# MAX_PERCENT. The threshold is a budget, not a target of zero: some repetition
# between wire adapters is legitimate, because two vendors can send the same
# shape for different reasons, and a detector that fails on any similarity
# would force an abstraction that hides that difference.
#
# What is left out, and why:
# - `target/`: build output.
# - `benchmarks/`: standalone binaries, not library code.
# - `examples/` and `fuzz/`: their own harnesses.
# - `tests/`: a fixture repeated in two test files is not production
#   duplication, and the tests are already counted by the file-length check.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

MIN_LINES="${MIN_LINES:-20}"
MIN_TOKENS="${MIN_TOKENS:-120}"
MAX_PERCENT="${MAX_PERCENT:-2}"

echo "Checking that duplicated code stays under $MAX_PERCENT%"

npx --yes "jscpd@${JSCPD_VERSION:-5.4.3}" \
    --min-lines "$MIN_LINES" \
    --min-tokens "$MIN_TOKENS" \
    --format rust \
    --ignore "**/target/**,**/benchmarks/**,**/examples/**,**/fuzz/**,**/tests/**" \
    --reporters console \
    --silent \
    --threshold "$MAX_PERCENT" \
    .

echo "Duplication is within the budget"
