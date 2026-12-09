#!/usr/bin/env bash
#
# The wasm targets, under one command.
#
# Two things are checked, and they are different:
#
# - the compilation matrix: every target the crates claim to build for
#   actually builds (`wasm32-unknown-unknown` for a `Fetch` host,
#   `wasm32-wasip2` for a `WASI` preview 2 component);
# - the browser transport, for real: `wasm-bindgen-test` runs the tests of
#   `norte-http` inside a real browser, not a mock of one.
#
# The targets are added when missing; the tools are installed the same way.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

targets=(wasm32-unknown-unknown wasm32-wasip2)

echo "== the compilation matrix"
for target in "${targets[@]}"; do
    if ! rustup target list --installed | grep -qx "$target"; then
        rustup target add "$target"
    fi
done
cargo check --workspace --all-features --lib --target wasm32-unknown-unknown --offline
cargo check --workspace --all-features --lib --target wasm32-wasip2 --offline

echo "== the browser transport, in a browser"
if ! command -v wasm-bindgen-test-runner >/dev/null 2>&1; then
    cargo install wasm-bindgen-cli --locked
fi
if ! command -v chromedriver >/dev/null 2>&1; then
    echo "chromedriver is not installed; install it with your package manager" >&2
    exit 1
fi
CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
    cargo test -p norte-http --target wasm32-unknown-unknown --offline

CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner cargo test -p norte-voyage --target wasm32-unknown-unknown --test browser --offline
