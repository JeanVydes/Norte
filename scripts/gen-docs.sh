#!/usr/bin/env bash
#
# AGENTS.md section 15: documentation that can be derived from code is
# generated from code, never hand-maintained.
#
# This script renders documentation tables from their sources and writes
# them between markers:
#
# - the facade's feature table, from `[features]` in norte/Cargo.toml;
# - the workspace crate tables, from Cargo metadata;
# - the protocol coverage table, from the evidence manifest and fixture paths.
#
# Inline guide links are checked locally, including repository source links.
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
import tomllib
from urllib.parse import unquote, urlsplit

check = sys.argv[1] == "1"
drift = []


def manifest(path):
    """One parsed manifest, read once per path."""
    if path not in _manifests:
        _manifests[path] = tomllib.loads(pathlib.Path(path).read_text())
    return _manifests[path]


_manifests = {}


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
    features = manifest("norte/Cargo.toml").get("features", {})
    lines = ["| Feature | Adds |", "| --- | --- |"]
    for name, values in features.items():
        adds = ", ".join(
            str(value).replace("dep:", "") for value in values
        )
        lines.append(f"| `{name}` | {adds} |")
    return "\n".join(lines)


def workspace_crates():
    """Every workspace member, with its manifest directory, name and summary.

    It is the one place members are read: both crate tables render from it, so
    a new member appears in each without a second extraction.
    """
    members = manifest("Cargo.toml")["workspace"]["members"]
    crates = []
    for member in members:
        package = manifest(f"{member}/Cargo.toml")["package"]
        crates.append((member, package["name"], package.get("description", "")))
    return crates


def crate_table():
    """The workspace members and their one-line description."""
    lines = ["| Crate | Responsibility |", "| --- | --- |"]
    for _, name, summary in workspace_crates():
        lines.append(f"| `{name}` | {summary} |")
    return "\n".join(lines)


def readme_crate_table():
    """The same members as the guide's table, linked and shortened."""
    lines = ["| Crate | Purpose |", "| --- | --- |"]
    for member, name, summary in workspace_crates():
        # The first sentence is enough for the README; the guide keeps all of it.
        short = summary.split(". ", 1)[0].rstrip(".")
        lines.append(f"| [`{name}`]({member}/) | {short}. |")
    return "\n".join(lines)


render(pathlib.Path("norte/src/lib.rs"), "features", feature_table(), prefix="//! ")
render(pathlib.Path("guide/src/reference/crates.md"), "crates", crate_table())
render(pathlib.Path("README.md"), "crates", readme_crate_table())

repository = manifest("Cargo.toml")["workspace"]["package"]["repository"].rstrip("/")
rows = ["| Operation | Checked native scope | Fixture source |", "| --- | --- | --- |"]
for row in pathlib.Path("guide/inference-evidence.tsv").read_text().splitlines():
    operation, scope, paths = row.split("\t")
    refs = []
    for filename in paths.split():
        path = pathlib.Path(filename)
        if not path.is_file():
            drift.append(f"missing inference fixture: {filename}")
        refs.append(f"[{path.parts[0]}:{path.stem}]({repository}/blob/main/{filename})")
    rows.append(f"| {operation} | {scope} | {', '.join(refs)} |")
render(pathlib.Path("guide/src/reference/inference.md"), "inference", "\n".join(rows))

# mdBook publishes only guide/src. A relative URL that resolves in the Git
# checkout may escape the published guide. Check simple inline Markdown links
# (including generated fixture links), without requesting any remote resource.
source = pathlib.Path("guide/src").resolve()
for page in source.rglob("*.md"):
    for raw in re.findall(r"\]\(([^()\s]+)\)", page.read_text()):
        link = urlsplit(raw)
        if not link.path:
            continue
        if not link.scheme and not link.netloc:
            local = (page.parent / unquote(link.path)).resolve()
            if not local.is_relative_to(source) or not local.exists():
                drift.append(f"{page.relative_to(source)}: unpublished guide link: {raw}")
            continue
        for kind in ("blob", "tree"):
            prefix = f"{repository}/{kind}/main/"
            if raw.startswith(prefix):
                path = pathlib.Path(unquote(urlsplit(raw.removeprefix(prefix)).path))
                exists = path.is_file() if kind == "blob" else path.is_dir()
                if not exists:
                    drift.append(f"{page.relative_to(source)}: missing repository {kind}: {raw}")
                break

if drift:
    for entry in drift:
        print(entry, file=sys.stderr)
    sys.exit(1)
PY
