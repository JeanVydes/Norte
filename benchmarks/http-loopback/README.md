# HTTP loopback

Exercises `OpenAiResponses::stream` through the default native HTTP client and a
real local TCP listener. The server independently reads HTTP/1 request framing
and emits a fixed SSE response; no provider, mock transport or credentials are
used.

Run an optimized build for measurements:

```sh
cargo run --release --manifest-path benchmarks/http-loopback/Cargo.toml
```

The summary reports request and response body bytes, encoder allocation count
and cumulative requested allocation bytes, plus median and p95 of 31 sequential
fresh-connection samples at 1, 16, 128 and 1,024 messages. Allocation counters
cover `request_body` plus JSON encoding on the benchmark thread; they exclude
the concurrently running local server. They count requested allocation sizes,
including reallocations, and are not retained bytes or peak memory. `VmRSS` and
`VmHWM` are Linux `/proc` snapshots outside the timed intervals; HWM is process
cumulative. `sample` rows preserve all individual timings in execution order.
Redirect stdout to retain the raw run, and record the revision, toolchain, lock
digest and machine alongside it.

The original clean-commit baseline and the paired final-phase comparison are
in [`results`](results). The paired run reports the request encoder's
allocation counts separately and records noisy timing results without claiming
a speedup.

This is a local HTTP/1.1 close-per-request measurement, not connection-pool,
TLS, HTTP/2, provider latency or model-throughput evidence. Request-body size is
produced by the adapter's public encoder. The local response is independently
authored and checked for a terminal neutral event. Repeated answers do not
imply semantic quality or live-provider conformance.
