#!/usr/bin/env bash
#
# AGENTS.md section 5 and the architecture rule that follows from it: every HTTP
# consumer inside Norte uses the canonical HTTP port, and protocol-specific
# semantics belong to protocol adapters, not to transport implementations.
#
# No crate may introduce its own HTTP client to work around a limitation of the
# shared contract. This check resolves each declared dependency to the package
# it really names, so a renamed dependency (`http-client = { package = "reqwest" }`)
# is not a way around it, and it covers every workspace member, not only the
# ones listed literally in `members`.
#
# What it proves is that no crate outside the allowed set depends on an HTTP
# client directly. It does not prove that every operation goes through the port:
# that is what the code review and the runtime tests are for.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

# The crates allowed to depend on an HTTP client, and why:
# - norte-http: the canonical transport, the only owner of HTTP.
allowed_http=("norte-http")
# A crate that may name an HTTP client for a mechanism that is not HTTP, as
# `crate:package`. Empty: the browser's WebSocket uses its own crate, not an
# HTTP client.
allowed_other=()
# The packages that are an HTTP client.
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
# `members` may hold globs (`crates/*`), so the patterns are expanded rather
# than matched literally.
members = []
for member in manifest["workspace"]["members"]:
    if any(character in member for character in "*?["):
        members.extend(
            str(path.relative_to(root))
            for path in sorted(root.glob(member))
            if (path / "Cargo.toml").exists()
        )
    else:
        members.append(member)

# The packages `[workspace.dependencies]` defines, by the key a member uses to
# inherit one: `reqwest = { workspace = true }` says nothing about the package
# itself, and the workspace table is where it is named.
inherited = {}
for key, declaration in manifest.get("workspace", {}).get("dependencies", {}).items():
    if isinstance(declaration, str):
        inherited[key] = declaration
    else:
        inherited[key] = declaration.get("package") or key

def package_of(key, declaration):
    """The package a dependency entry names, whatever its key is."""
    if isinstance(declaration, str):
        return declaration
    # A table names its package explicitly when it is renamed, and defers to
    # the workspace when it inherits one.
    if declaration.get("workspace") is True:
        return inherited.get(key, key)
    return declaration.get("package") or key

offenders = []
for member in members:
    path = root / member / "Cargo.toml"
    if not path.exists():
        continue
    package = tomllib.loads(path.read_text())
    name = package["package"]["name"]
    if name in allowed_http:
        continue
    declared = set()
    tables = [package]
    tables.extend(package.get("target", {}).values())
    for table in tables:
        for section in ("dependencies", "dev-dependencies", "build-dependencies"):
            for key, declaration in table.get(section, {}).items():
                if package_of(key, declaration) in clients:
                    declared.add(key)
    for dep in sorted(declared):
        if f"{name}:{dep}" in allowed_other:
            continue
        offenders.append(f"{member}/Cargo.toml: {name} depends on {dep}")

if offenders:
    print("HTTP clients outside norte-http:")
    for offender in offenders:
        print(f"  {offender}")
    print("Use norte_http::HttpTransport instead of a client of your own.")
    sys.exit(1)
print("No crate outside norte-http declares an HTTP client")
PY
