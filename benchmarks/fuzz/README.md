# Parser fuzz smoke campaign

The checked-in seed archive and runner cover the seven production parser
targets in the repository's separate `fuzz/` workspace. The runner extracts
the archive into a temporary directory, runs targets sequentially and never
mutates the ignored working corpus.

Run with a nightly toolchain and `cargo-fuzz` installed:

```sh
cargo +nightly fuzz build
PYTHONDONTWRITEBYTECODE=1 python3 scripts/run_fuzz_smoke.py
```

Each target gets up to 20,000 executions or 30 seconds, with libFuzzer's final
coverage summary and seed recorded in `results-2026-12-11-smoke.jsonl`. The
2026-12-11 run completed 140,000 executions with exit code 0 for all seven
targets and no crash artifacts. Seeds are randomized, so coverage counts can
vary. This is a smoke campaign, not a proof of parser correctness.

The packed starting corpus is `corpus-seed-2026-12-11.tar.gz`; target names
match `fuzz/fuzz_targets/`. Keep the archived inputs synthetic and review any
new crash artifact before adding it to the regression fixtures.
