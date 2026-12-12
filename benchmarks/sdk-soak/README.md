# Norte SDK local soak

This standalone binary repeatedly runs the production `OpenAiResponses` adapter and default `norte-http` transport against a synthetic persistent HTTP/1.1 peer bound to `127.0.0.1`. It sends only generated text and never reads credentials or calls a provider. The workload uses eight concurrent workers, cycling user messages at 128 B, 4 KiB and 64 KiB, for 15 minutes. Each worker drains every Responses stream through its terminal event before issuing the next request.

## Reproduce

From the Norte repository root:

```sh
CARGO_NET_OFFLINE=true cargo run --release --manifest-path benchmarks/sdk-soak/Cargo.toml \
  > benchmarks/sdk-soak/results-2026-12-11.jsonl
```

The JSONL file contains one metadata record, a ten-second time series, and a final summary. Each sample reports window request counts and p50/p95 end-to-end latency in microseconds, cumulative successes, errors, request-size mix, process allocator live/peak bytes, Linux RSS/HWM, file descriptors, socket descriptors, OS tasks, worker tasks, and loopback peer connection/request counters. A zero latency percentile means no successful request completed in that sample window.

The allocator counts Rust allocation sizes and tracks live bytes; it does not include allocator metadata, fragmentation or memory-mapped regions. RSS/HWM are process-wide Linux `/proc` values. Descriptor, socket and task counts are sampled from `/proc`; they are not portable, so the binary is intended for Linux. Tokio is multi-threaded with its default worker-thread count, and this run records the observed OS task count. Timing and memory values describe one host/runtime and are evidence, not a CI threshold.

The captured host is Debian x86_64 (`Linux 6.12.117+deb13-amd64`), Rust `1.100.1`, with 12 logical CPUs visible to the process and 17.4 GiB host RAM. The process has no cgroup v2 memory or CPU quota exposed at `/sys/fs/cgroup/memory.max` or `cpu.max`; host memory pressure and other concurrent system activity can still affect measurements. This build runs Tokio's default multi-thread runtime; observed process task counts are included in each sample.

The peer accepts persistent connections and closes its handler tasks during orderly shutdown. Worker tasks are joined before the listener is stopped. No timing gate is included in CI.

## Run record

The full 900-second run is stored in `results-2026-12-11.jsonl` (90 ten-second samples, 159,752 successful requests, zero failures). The size mix was 53,250 small, 53,251 medium and 53,251 large requests, for 177.5 successful requests/second overall. Window p95 latency ranged from 48.8 to 56.0 ms.

Between the first and last samples, allocator live bytes moved from 2,140,672 to 1,611,528; the measured live-allocation peak was 4,046,466 bytes. RSS was 16,920 KiB at the first sample, 17,884 KiB at the last, and reached a 21,940 KiB high-water mark. OS task count stayed at 13. File descriptors fluctuated from 29 to 33, socket descriptors from 22 to 26, and active peer sockets from 9 to 11 with a peak of 12. The peer accepted 16 connections total, compared with 10 initially; counts later returned to 31 FDs, 24 socket FDs and 10 active peer sockets. This bounded replacement/retirement pattern is consistent with pooled keep-alive connection churn; it did not grow monotonically and produced no failed requests.

The final sample records zero client tasks. The process then exited successfully after `stop_peer` stopped the listener, aborted and joined all peer connection handlers, and returned from the run. These results show no cumulative resource growth in this local workload; they do not establish behavior under remote network conditions or other transports.
