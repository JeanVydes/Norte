#!/usr/bin/env bash
#
# AGENTS.md section 16: an unused dependency is dead weight.
#
# `cargo machete` is the tool that finds them; this wrapper is what CI and
# `scripts/check.sh` call, so the command is the same everywhere. It skips
# cleanly when the tool is not installed rather than pretending the check ran.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

if ! command -v cargo-machete >/dev/null 2>&1; then
    echo "cargo-machete is not installed; skipping the unused-dependency check"
    echo "install it with: cargo install cargo-machete"
    exit 0
fi

cargo machete
