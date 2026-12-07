"""Runs the whole gate set, in the order a failure is cheapest to fix.

It is one command per task, in the language this environment already has, so
it runs where the Rust toolchain does. Every step is the same command CI
runs; the script stops at the first one that fails and says which.
"""

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

STEPS = [
    ("format", ["cargo", "fmt", "--all", "--", "--check"]),
    ("clippy", ["cargo", "clippy", "--workspace", "--all-targets", "--offline", "--", "-D", "warnings"]),
    ("tests", ["cargo", "test", "--workspace", "--offline"]),
    ("docs", ["cargo", "doc", "--workspace", "--no-deps", "--document-private-items", "--offline"]),
    ("wasm", ["cargo", "check", "--workspace", "--lib", "--target", "wasm32-unknown-unknown", "--offline"]),
    ("wasi", ["cargo", "check", "-p", "norte-http", "--target", "wasm32-wasip2", "--features", "wasi-http", "--offline"]),
    ("dependencies", ["bash", "scripts/check-dependencies.sh"]),
    ("file length", ["bash", "scripts/check-file-length.sh"]),
    ("generated docs", ["bash", "scripts/gen-docs.sh", "--check"]),
]


def main() -> int:
    for name, command in STEPS:
        print(f"\n== {name}: {' '.join(command)}", flush=True)
        environment = None
        if name == "docs":
            import os
            environment = {**os.environ, "RUSTDOCFLAGS": "-D warnings"}
        result = subprocess.run(command, cwd=ROOT, env=environment)
        if result.returncode != 0:
            print(f"\n{name} failed", file=sys.stderr)
            return result.returncode
    print("\nevery gate passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
