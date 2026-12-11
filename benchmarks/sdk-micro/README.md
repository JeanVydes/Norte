# Local SDK microbenchmarks

One offline command measures two production Rust paths. It does **not** run Norte Code,
a provider, a socket or a scripted model. Full loopback HTTP and live inference
answer different questions; neither is reported here.

## Run

From the SDK workspace, with Python 3.10+, an installed Rustup toolchain, a
populated Cargo cache and the workspace `Cargo.lock`:

```sh
python3 benchmarks/sdk-micro/run.py --toolchain 1.99.1 --profile test
```

No downloads or credentials. If the ignored workspace lock is absent, generate
it with `cargo +1.99.1 generate-lockfile --offline` from a populated cache.
Keep that exact lock to repeat the resolved dependency set; its SHA-256 is in the
manifest. For optimized code use `--profile release` (separate build, opt-level 3).
The default test profile uses opt-level 0. Both disable debug info and incremental
compilation. One Cargo job builds both probes **before** the timed runs.

The runner prints a fresh `target/sdk-micro/<UTC run>/report.md`; `--out DIRECTORY`
requires a new directory. No timing output is tracked by default. Compare clean
committed trees on the same idle machine with identical toolchain, profile, lock,
and fixture sizes. Dirty runs are exploratory: an executable digest identifies
the artifact but cannot recover uncommitted source. CPU frequency and scheduling
are uncontrolled.

## What is timed

| Workload | Paired variants and correctness check | Included work |
|---|---|---|
| Batch host preflight | 1, 100 and 1,000 typed `ModelRequest` rows with Unicode/escaping. Same rows and 64 KiB per-item cap; both paths warmed outside timing. | Bounded JSON encoding and dropping its output versus exact bounded serialization counting through `BatchBody::check_item`. Not native file submission or a 50,000-row manifest. |
| SSE decode | The public `SseDecoder` receives the same 2,048 valid UTF-8 multiline events in 64 B or 4 KiB chunks. Both reconstruct every event's id, name, data and order before timing. | Parser construction, incremental input, event consumption/drop and finalization. No HTTP, wire-specific JSON decoding or socket waits. |

Seven timed rounds per variant; first/second position alternates. **56 raw samples**
in eight groups. Reports show min, median, max and median absolute deviation (MAD),
not confidence limits. Rates are records or bytes per second at the median time.
An SSE record is one event; a Batch record is one row. Batch `input_bytes` is the
exact encoded JSON size measured before trials, even for the counted path. Byte
totals and largest single output Vec capacity do not measure total allocations or RSS.

## Artifacts

* `samples.jsonl`: individual observations; `kind=sample`, report-emission timestamp,
  numeric `elapsed_ns`, records, bytes, round, position and workload-specific
  sizes. `null` means not applicable, not a measured zero.
* `summary.csv` and `report.md`: grouped measurements, no discarded samples.
* `run.manifest.json`: common `norte.bench.manifest/1` envelope, measurement schema
  `norte.sdk_micro/1`, mode, UTC times, full Git revision/dirty state, toolchain,
  platform, build commands, executable digests, lockfile and measured-source
  fingerprints. Application environment and credentials are not captured. Source
  fingerprint covers both probes and package Rust sources, root/package manifests,
  lockfile and runner. Binary digests identify the actual linked executables.

Validate the collector without building Rust:
`python3 -B -m unittest discover -s benchmarks/sdk-micro -p 'test_*.py'`.

This is not an SDK-wide performance score. Large manifests, more wire encoders/decoders,
transport loopback, allocator/RSS measurements, WASM, telemetry, cancellation
and live inference require separate workloads and evidence.
