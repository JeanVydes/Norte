#!/usr/bin/env python3
"""Run the checked-in parser corpora through every cargo-fuzz target."""

import argparse
import json
import re
import subprocess
import tarfile
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGETS = (
    "anthropic_messages",
    "openai_responses",
    "openai_chat",
    "gemini_generate",
    "bedrock_eventstream",
    "bedrock_converse_events",
    "sse",
)
CORPUS = ROOT / "benchmarks/fuzz/corpus-seed-2026-12-11.tar.gz"


def execute(command: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(command, cwd=ROOT, text=True, capture_output=True, check=False)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--output",
        type=Path,
        default=ROOT / "benchmarks/fuzz/results-2026-12-11-smoke.jsonl",
        help="write sanitized per-target run summaries",
    )
    args = parser.parse_args()

    build = execute(["cargo", "+nightly", "fuzz", "build"])
    if build.returncode:
        raise SystemExit(build.stderr or build.stdout)

    rows = []
    with tempfile.TemporaryDirectory(prefix="norte-fuzz-corpus-") as temp:
        corpus_root = Path(temp)
        with tarfile.open(CORPUS, "r:gz") as archive:
            archive.extractall(corpus_root, filter="data")
        for target in TARGETS:
            command = [
                "cargo",
                "+nightly",
                "fuzz",
                "run",
                target,
                str(corpus_root / target),
                "--",
                "-runs=20000",
                "-max_total_time=30",
                "-print_final_stats=1",
            ]
            run = execute(command)
            output = run.stdout + "\n" + run.stderr
            seed = re.search(r"INFO: Seed: (\d+)", output)
            done = re.search(
                r"#(\d+)\s+DONE\s+cov: (\d+) ft: (\d+) corp: ([^\s]+)", output
            )
            row = {
                "target": target,
                "exit_code": run.returncode,
                "seed": int(seed.group(1)) if seed else None,
                "completed_runs": int(done.group(1)) if done else None,
                "coverage_edges": int(done.group(2)) if done else None,
                "features": int(done.group(3)) if done else None,
                "corpus": done.group(4) if done else None,
                "command": (
                    "cargo +nightly fuzz run <target> <checked-in-corpus-copy> -- "
                    "-runs=20000 -max_total_time=30 -print_final_stats=1"
                ),
            }
            rows.append(row)
            print(json.dumps(row, sort_keys=True), flush=True)
            if run.returncode:
                raise SystemExit(run.returncode)
            if not done:
                raise SystemExit(f"{target}: missing libFuzzer final summary")

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(
        "".join(json.dumps(row, sort_keys=True) + "\n" for row in rows),
        encoding="utf-8",
    )


if __name__ == "__main__":
    main()
