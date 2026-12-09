#!/usr/bin/env bash
# Check direct declarations, not arbitrary network I/O or transitive clients.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
python3 scripts/check_http_owner.py
