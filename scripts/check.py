"""Run the local verification set, stopping at the first failure.

CI separately exercises a toolchain matrix, MSRV, fuzzing, and security
checks. This command does not run live provider tests.
"""

import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

STEPS = [
    ("format", ["cargo", "fmt", "--all", "--", "--check"]),
    ("clippy", ["cargo", "clippy", "--workspace", "--all-features", "--all-targets", "--offline", "--", "-D", "warnings"]),
    ("tests", ["cargo", "test", "--workspace", "--all-features", "--offline"]),
    ("docs", ["cargo", "doc", "--workspace", "--all-features", "--no-deps", "--document-private-items", "--offline"]),
    ("wasm targets and browser", ["bash", "scripts/check-wasm.sh"]),
    ("HTTP owner fixture", ["python3", "-B", "scripts/test_http_owner.py"]),
    ("HTTP owner", ["bash", "scripts/check-http-owner.sh"]),
    ("duplication", ["bash", "scripts/check-duplication.sh"]),
    ("dependencies", ["bash", "scripts/check-dependencies.sh"]),
    ("external wire without vendor features", ["python3", "-B", "scripts/check_layer_ownership.py", "--minimal-consumer"]),
    ("file length", ["bash", "scripts/check-file-length.sh"]),
    ("generated docs", ["bash", "scripts/gen-docs.sh", "--check"]),
    (
        "cookbook format",
        ["cargo", "fmt", "--manifest-path", "examples/cookbook/Cargo.toml", "--", "--check"],
    ),
    (
        "cookbook compile",
        ["cargo", "check", "--manifest-path", "examples/cookbook/Cargo.toml", "--all-features", "--all-targets", "--locked", "--offline"],
    ),
    (
        "cookbook clippy",
        ["cargo", "clippy", "--manifest-path", "examples/cookbook/Cargo.toml", "--all-features", "--all-targets", "--locked", "--offline", "--", "-D", "warnings"],
    ),
    (
        "cookbook tests",
        ["cargo", "test", "--manifest-path", "examples/cookbook/Cargo.toml", "--all-features", "--all-targets", "--locked", "--offline"],
    ),
    ("guide Rust examples", ["python3", "-B", "scripts/check-guide-rust.py"]),
    ("unused dependencies", ["cargo", "machete"]),
    ("licenses and advisories", ["cargo", "deny", "check"]),
]

ENVIRONMENT = {"docs": {"RUSTDOCFLAGS": "-D warnings"}}


def main() -> int:
    for name, command in STEPS:
        print(f"\n== {name}: {' '.join(command)}", flush=True)
        environment = {**os.environ, **ENVIRONMENT.get(name, {})}
        result = subprocess.run(command, cwd=ROOT, env=environment)
        if result.returncode != 0:
            print(f"\n{name} failed", file=sys.stderr)
            return result.returncode
    print("\nall configured local checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
