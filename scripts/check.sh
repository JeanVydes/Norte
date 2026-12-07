#!/usr/bin/env bash
#
# AGENTS.md section 16: one command per task.
#
# Runs every gate the repository requires, in the order a failure is cheapest
# to fix, and stops at the first one that fails. CI runs the same gates; this is
# how an agent or a human runs them all with one command.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

run() {
    echo
    echo "== $*"
    "$@"
}

run cargo fmt --all -- --check
run cargo clippy --workspace --all-targets --offline -- -D warnings
run cargo test --workspace --offline
run env RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --offline
run cargo check --workspace --lib --target wasm32-unknown-unknown --offline
run bash scripts/check-dependencies.sh
run bash scripts/check-file-length.sh
run bash scripts/gen-docs.sh --check
run bash scripts/check-unused-deps.sh
