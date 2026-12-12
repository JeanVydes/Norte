# HTTP transport depth

Runs the public `OpenAiResponses::stream` path through Norte's default
`HttpClient` against an independently implemented local HTTP/1.1 peer. The
peer uses persistent connections and writes its own Responses SSE events.
There are no credentials, external services or simulated SDK replacements.

Run an optimized measurement from the repository root:

```sh
cargo run --release --manifest-path benchmarks/http-transport-depth/Cargo.toml \
  > benchmarks/http-transport-depth/results-$(date -u +%Y%m%dT%H%M%SZ).txt
```

The scenarios measure 40 sequential requests and connection reuse, 64 requests
with eight concurrent callers, a 4 MiB response consumed with a delay after
each text event, cancellation after the first response metadata event, and
request bodies from 4 KiB through 4 MiB repeated eight times after a warm-up.
The memory rows expose cumulative growth after each repeat. The cancellation
result measures time from dropping the neutral stream until the local peer
observes socket closure. It says nothing about canceling remote inference or
billing.

The process-wide allocator counters report allocation calls and requested
bytes during each measured operation. Live and peak-live deltas and Linux
`VmRSS`/`VmHWM` are measured separately. The allocator and RSS scopes include
both Norte and the local peer in this single-thread runtime; they cannot isolate
SDK-only heap, kernel socket buffers or retained allocator arenas. The reported
timings include the TCP peer and adapter as an end-to-end local measurement.
Use the actual connection and request counts to check reuse and concurrency;
repeat on an otherwise idle host before comparing revisions.

The retained run is [`results-2026-12-11.txt`](results-2026-12-11.txt). It
observed 40 requests on one reused connection and eight active requests at the
concurrency peak; the server handled all 64 concurrent-scenario requests.
Across eight warm runs at each request size, live memory remained at the same
post-warm-up level (96 bytes of process-wide measurement drift); per-operation
retained deltas were zero. A 4 MiB request peaked at about 12.0 MiB of
additional live heap and 33 MiB process HWM in this run. Treat these as one
host's end-to-end observations, not isolated SDK allocation guarantees.

The harness also runs a separate TLS/HTTP/2 scenario using an injected reqwest
transport that trusts only an ephemeral loopback certificate. Its server
accepts only ALPN `h2`, verifies 40 requests reuse one connection, then verifies
64 concurrent requests multiplex on one warmed connection. This validates the
public adapter with a host-provided transport; it does not change or verify the
default native transport's certificate trust-store configuration. Evidence is
in [`results-tls-h2-2026-12-12.txt`](results-tls-h2-2026-12-12.txt).

These local peers do not cover WebSockets, provider latency, token accounting,
or multi-process contention.
