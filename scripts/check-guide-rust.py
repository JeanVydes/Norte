#!/usr/bin/env python3
"""Compile every non-ignored Rust fence in the mdBook guide."""

from __future__ import annotations

import os
import pathlib
import re
import shutil
import subprocess
import tempfile


ROOT = pathlib.Path(__file__).resolve().parents[1]
COOKBOOK = ROOT / "examples/cookbook"
FENCE = re.compile(r"^```(?P<info>[^\n]*)\n(?P<code>.*?)^```\s*$", re.M | re.S)


def compile_snippet(path: pathlib.Path, number: int, info: str, code: str) -> str:
    """Wrap a rustdoc-style fragment in a temporary Cargo example."""
    flags = {value.strip() for value in info.split(",")}
    if "ignore" in flags:
        raise RuntimeError(f"{path}:{number}: ignored Rust fences are not accepted")
    if not re.search(r"(?m)^\s*(?:async\s+)?fn\s+main\s*\(", code):
        functions = re.findall(
            r"(?m)^\s*(?:(?:pub(?:\([^)]*\))?)\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(",
            code,
        )
        references = "\n".join(f"let _ = {name};" for name in functions)
        if "?" in code:
            code = (
                "fn main() -> Result<(), Box<dyn std::error::Error>> {\n"
                f"{code}\n{references}\nOk(())\n}}\n"
            )
        else:
            code = f"fn main() {{\n{code}\n{references}\n}}\n"
    return code


def discover_snippets() -> list[tuple[pathlib.Path, int, str, str]]:
    snippets: list[tuple[pathlib.Path, int, str, str]] = []
    for path in sorted((ROOT / "guide/src").rglob("*.md")):
        for number, match in enumerate(FENCE.finditer(path.read_text()), start=1):
            info = match.group("info").strip()
            if info.split(",", 1)[0].strip() == "rust":
                snippets.append((path, number, info, match.group("code")))
    if not snippets:
        raise RuntimeError("no Rust examples found in guide/src")
    return snippets


def create_snippet_project(temp: pathlib.Path, snippets: list[tuple[pathlib.Path, int, str, str]]) -> None:
    manifest = (COOKBOOK / "Cargo.toml").read_text()
    manifest = manifest.replace(
        'path = "../../norte"',
        f'path = "{(ROOT / "norte").as_posix()}"',
    )
    (temp / "Cargo.toml").write_text(manifest)
    shutil.copyfile(COOKBOOK / "Cargo.lock", temp / "Cargo.lock")
    examples = temp / "examples"
    examples.mkdir()
    for index, (path, number, info, code) in enumerate(snippets):
        name = f"guide_{path.stem}_{number}_{index}"
        source = compile_snippet(path, number, info, code)
        (examples / f"{name}.rs").write_text(source)
        print(f"checking {path.relative_to(ROOT)} Rust fence {number}")


def cargo_check(temp: pathlib.Path) -> None:
    subprocess.run(
        [
            "cargo",
            "check",
            "--manifest-path",
            str(temp / "Cargo.toml"),
            "--all-targets",
            "--locked",
        ],
        cwd=ROOT,
        env={
            **os.environ,
            "CARGO_TARGET_DIR": str(ROOT / "target/guide-rust-examples"),
        },
        check=True,
    )


def main() -> None:
    snippets = discover_snippets()
    temp = pathlib.Path(tempfile.mkdtemp(prefix=".guide-rust-", dir=COOKBOOK))
    try:
        create_snippet_project(temp, snippets)
        cargo_check(temp)
        print(f"compiled {len(snippets)} guide Rust example(s)")
    finally:
        shutil.rmtree(temp)


if __name__ == "__main__":
    main()
