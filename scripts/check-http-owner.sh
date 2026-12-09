#!/usr/bin/env bash
#
# AGENTS.md section 5 and the architecture rule that follows from it: every HTTP
# consumer inside Norte uses the canonical HTTP port, and protocol-specific
# semantics belong to protocol adapters, not to transport implementations.
#
# No crate may introduce its own HTTP client to work around a limitation of the
# shared contract. This check reads the workspace manifests and fails when a
# crate outside the allowed set depends on an HTTP client directly.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

# The crates allowed to depend on an HTTP client, and why:
# - norte-http: the canonical transport, the only owner of HTTP.
# - norte-tools: the browser's CDP WebSocket client, not HTTP. Its control calls
#   go through norte-http; the WebSocket is a different mechanism.
allowed_http=("norte-http")
# A crate that may name an HTTP client for a mechanism that is not HTTP.
allowed_other=("norte-tools:reqwest")
# The dependencies that are an HTTP client.
clients=("reqwest" "hyper" "ureq" "isahc" "surf")

python3 - "${allowed_http[@]}" -- "${allowed_other[@]}" -- "${clients[@]}" <<'PY'
import pathlib
import sys
import tomllib

args = sys.argv[1:]
first = args.index("--")
second = args.index("--", first + 1)
allowed_http = set(args[:first])
allowed_other = set(args[first + 1:second])
clients = set(args[second + 1:])

root = pathlib.Path(".")
manifest = tomllib.loads((root / "Cargo.toml").read_text())
members = manifest["workspace"]["members"]
offenders = []
for member in members:
    path = root / member / "Cargo.toml"
    if not path.exists():
        continue
    package = tomllib.loads(path.read_text())
    name = package["package"]["name"]
    if name in allowed_http:
        continue
    declared = []
    for section in ("dependencies", "dev-dependencies", "build-dependencies"):
        section_deps = package.get(section, {})
        declared.extend(dep for dep in section_deps if dep in clients)
        # A workspace dependency is declared by name under the target tables too.
    for table, entries in package.get("target", {}).items():
        for section in ("dependencies", "dev-dependencies", "build-dependencies"):
            declared.extend(dep for dep in entries.get(section, {}) if dep in clients)
    for dep in sorted(set(declared)):
        if f"{name}:{dep}" in allowed_other:
            continue
        offenders.append(f"{member}/Cargo.toml: {name} depends on {dep}")

if offenders:
    print("HTTP clients outside norte-http:")
    for offender in offenders:
        print(f"  {offender}")
    print("Use norte_http::HttpTransport instead of a client of your own.")
    sys.exit(1)
print("Every HTTP consumer uses the shared transport")
PY
