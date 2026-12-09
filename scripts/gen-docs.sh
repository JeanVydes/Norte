#!/usr/bin/env bash
#
# AGENTS.md section 15: documentation that can be derived from code is
# generated from code, never hand-maintained.
#
# This script renders two blocks from their single source of truth and writes
# them between markers:
#
# - the facade's feature table, from `[features]` in norte/Cargo.toml;
# - the crate table of the guide, from the workspace members.
#
# `--check` regenerates in memory and fails on any drift, which is what CI runs:
# a stale generated block fails the build instead of being silently wrong.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

check=0
if [[ "${1:-}" == "--check" ]]; then
    check=1
fi

python3 - "$check" <<'PY'
import pathlib
import re
import sys

check = sys.argv[1] == "1"
drift = []


def render(path, name, body, prefix=""):
    """Replaces the block between `name` markers, or reports the drift.

    `prefix` is prepended to every line of the body, which is what a block
    inside a doc comment needs.
    """
    text = path.read_text()
    start = f"{prefix}<!-- BEGIN GENERATED: {name} -->"
    end = f"{prefix}<!-- END GENERATED: {name} -->"
    pattern = re.compile(re.escape(start) + r".*?" + re.escape(end), re.DOTALL)
    if not pattern.search(text):
        drift.append(f"{path}: no {name} markers")
        return
    lines = body.rstrip().splitlines()
    rendered = "\n".join([start, *(prefix + line for line in lines), end])
    if pattern.search(text).group(0) == rendered:
        return
    if check:
        drift.append(f"{path}: the {name} block is stale")
        return
    path.write_text(pattern.sub(lambda _: rendered, text, count=1))


def feature_table():
    """The facade's features, read from its manifest."""
    manifest = pathlib.Path("norte/Cargo.toml").read_text()
    section = manifest.split("[features]", 1)[1].split("\n[", 1)[0]
    lines = ["| Feature | Adds |", "| --- | --- |"]
    for line in section.splitlines():
        line = line.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        name, value = line.split("=", 1)
        adds = value.strip().strip("[]").replace('"', "").replace("dep:", "")
        adds = ", ".join(part.strip() for part in adds.split(",") if part.strip())
        lines.append(f"| `{name.strip()}` | {adds} |")
    return "\n".join(lines)


def crate_table():
    """The workspace members and their one-line description."""
    manifest = pathlib.Path("Cargo.toml").read_text()
    members = re.findall(r'^\s*"([^"]+)",\s*$', manifest.split("members = [", 1)[1].split("]", 1)[0], re.M)
    lines = ["| Crate | Responsibility |", "| --- | --- |"]
    for member in members:
        package = pathlib.Path(member, "Cargo.toml").read_text()
        name = re.search(r'^name = "([^"]+)"', package, re.M).group(1)
        description = re.search(r'^description = "([^"]+)"', package, re.M)
        summary = description.group(1) if description else ""
        lines.append(f"| `{name}` | {summary} |")
    return "\n".join(lines)


def readme_crate_table():
    """The same members as the guide's table, linked and shortened.

    It is derived from the members and their manifests too, so a new crate
    appears here without anyone editing the table.
    """
    manifest = pathlib.Path("Cargo.toml").read_text()
    members = re.findall(r'^\s*"([^"]+)",\s*$', manifest.split("members = [", 1)[1].split("]", 1)[0], re.M)
    lines = ["| Crate | Purpose |", "| --- | --- |"]
    for member in members:
        package = pathlib.Path(member, "Cargo.toml").read_text()
        name = re.search(r'^name = "([^"]+)"', package, re.M).group(1)
        description = re.search(r'^description = "([^"]+)"', package, re.M)
        summary = description.group(1) if description else ""
        # The first sentence is enough for the README; the guide keeps all of it.
        summary = summary.split(". ", 1)[0].rstrip(".")
        lines.append(f"| [`{name}`]({member}/) | {summary}. |")
    return "\n".join(lines)


render(pathlib.Path("norte/src/lib.rs"), "features", feature_table(), prefix="//! ")
render(pathlib.Path("guide/src/reference/crates.md"), "crates", crate_table())
render(pathlib.Path("README.md"), "crates", readme_crate_table())

if drift:
    for entry in drift:
        print(entry, file=sys.stderr)
    sys.exit(1)
PY
