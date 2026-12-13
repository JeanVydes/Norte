#!/usr/bin/env bash
#
# AGENTS.md section 15: documentation that can be derived from code is
# generated from code, never hand-maintained.
#
# This script renders documentation blocks from their sources of truth and
# writes them between markers:
#
# - the facade feature table and crate tables, from Cargo manifests;
# - the cookbook inventory and README examples, from cookbook sources;
# - the inference status legend and evidence matrix, from the checked ledger.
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
        lines.append(
            f"| [`{name}`](https://github.com/JeanVydes/Norte/tree/main/{member}) | {short}. |"
        )
    return "\n".join(lines)


def evidence_statuses():
    """The meanings of the support matrix's closed status vocabulary."""
    return {
        "Contract": "A neutral public contract exists; no productive adapter is claimed.",
        "Implemented": "Production adapter code exists, but the stated scope has no cited fixture or live evidence.",
        "Fixture verified": "A deterministic local fixture covers the stated scope; this is not live-service certification.",
        "Live verified": "A cited live case ran for the stated service/model; it does not certify other accounts or models.",
        "Unsupported": "The named adapter or runtime explicitly rejects this request shape.",
        "Unknown": "Available evidence is insufficient; do not infer compatibility or support.",
    }


def evidence_status_table():
    """Render status meanings from the same vocabulary used by the matrix."""
    lines = ["| Status | Meaning |", "| --- | --- |"]
    for status, meaning in evidence_statuses().items():
        lines.append(f"| {status} | {meaning} |")
    return "\n".join(lines)


def inference_table():
    """Render the curated status/evidence ledger into the guide matrix."""
    valid_statuses = evidence_statuses()
    lines = [
        "| Status | Operation or surface | Verified scope | Evidence |",
        "| --- | --- | --- | --- |",
    ]
    for row in pathlib.Path("guide/inference-evidence.tsv").read_text().splitlines():
        status, operation, scope, paths = row.split("\t")
        if status not in valid_statuses:
            drift.append(f"invalid inference status: {status}")
        refs = []
        for filename in paths.split():
            path = pathlib.Path(filename)
            if not path.is_file():
                drift.append(f"missing inference evidence: {filename}")
            refs.append(
                f"[{path.parts[0]}:{path.stem}](https://github.com/JeanVydes/Norte/blob/main/{filename})"
            )
        lines.append(
            f"| {status} | {operation} | {scope} | {', '.join(refs)} |"
        )
    return "\n".join(lines)


def cookbook_table():
    """List actual cookbook source files and their first doc-comment line."""
    lines = ["| Example | What it demonstrates |", "| --- | --- |"]
    paths = sorted(pathlib.Path("examples/cookbook/examples").glob("*.rs"))
    for path in paths:
        source = path.read_text().splitlines()
        summary = next(
            (line[3:].strip() for line in source if line.startswith("//! ")),
            None,
        )
        if not summary:
            drift.append(f"cookbook example has no `//!` description: {path}")
            continue
        summary = summary.replace("|", "\\|")
        lines.append(f"| `{path.stem}` | {summary} |")
    return "\n".join(lines)


render(pathlib.Path("norte/src/lib.rs"), "features", feature_table(), prefix="//! ")
render(pathlib.Path("guide/src/reference/crates.md"), "crates", crate_table())
render(pathlib.Path("README.md"), "crates", readme_crate_table())
render(
    pathlib.Path("README.md"),
    "responses-quickstart",
    "```rust\n" + pathlib.Path("examples/cookbook/examples/responses.rs").read_text() + "```",
)
render(
    pathlib.Path("README.md"),
    "subq-responses-quickstart",
    "```rust\n" + pathlib.Path("examples/cookbook/examples/subq_responses.rs").read_text() + "```",
)
render(
    pathlib.Path("examples/cookbook/README.md"),
    "cookbook-examples",
    cookbook_table(),
)
render(
    pathlib.Path("guide/src/reference/inference.md"),
    "evidence-statuses",
    evidence_status_table(),
)
render(
    pathlib.Path("guide/src/reference/inference.md"),
    "inference",
    inference_table(),
)

if drift:
    for entry in drift:
        print(entry, file=sys.stderr)
    sys.exit(1)
PY
