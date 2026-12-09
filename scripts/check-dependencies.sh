#!/usr/bin/env bash
# The CI and local entry point for NFR-ARCH-1. Cargo resolves optional features,
# renamed packages and all platforms; dev/build-only paths do not ship at runtime.
set -euo pipefail
cd "$(dirname "$0")/.."
python3 -B scripts/test_layer_ownership.py
exec python3 -B scripts/check_layer_ownership.py
