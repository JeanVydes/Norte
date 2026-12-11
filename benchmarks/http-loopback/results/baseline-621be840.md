# HTTP loopback baseline

- SDK revision: `621be840ed56e706b28e512d0d574d8af09eae8c`.
- SDK source working tree: clean at baseline; the benchmark runner was a local
  uncommitted addition. No production source was modified for this measurement.
- Toolchain: `rustc 1.100.1 (20ddd0171 2026-11-25)`; release profile.
- Host: Debian 13, Linux `6.12.117+deb13-amd64`, AMD Ryzen 5 5500U, 12 logical CPUs.
- Run: `2026-12-11T07:07:44Z`.
- Workspace lock SHA-256: `4a820382d9fcc175a5d752e9c63857e731a1ca518d49f58f3347aaf8349794e3`.
- Benchmark lock SHA-256: `875a378c77edc0caa882a1c86b86969845013174c9386fde05ef8e8f1a3615c0`.
- Executable SHA-256: `a8288964b290fd496e0b68606b095eddfb8e7ff090b4c62ecd86cc55aaa3409c`.
- Command: `cargo run --release --manifest-path benchmarks/http-loopback/Cargo.toml`.

| Messages | Request body B | Response body B | Samples | Median µs | P95 µs | Cumulative VmHWM KiB |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 177 | 165 | 31 | 613 | 950 | 7052 |
| 16 | 1962 | 165 | 31 | 612 | 744 | 7052 |
| 128 | 15290 | 165 | 31 | 794 | 889 | 7232 |
| 1024 | 121914 | 165 | 31 | 2223 | 2523 | 9292 |

The timings include request preparation, JSON encoding, a new native HTTP/1.1
loopback connection, response framing, SSE decoding and terminal-event
validation. The warmup is excluded. `VmHWM` is the operating system's process
high-water mark, sampled after each scenario; it is not allocation count or a
per-scenario peak. Individual timings are in `baseline-621be840.csv`.

This is a single baseline run on a shared workstation. P95 uses 31 samples and
is descriptive only. It does not measure TLS, HTTP/2, keep-alive, provider
latency, model throughput, or production memory behavior. The server closes each
connection, so the connection count equals completed requests including one
warmup per size.
