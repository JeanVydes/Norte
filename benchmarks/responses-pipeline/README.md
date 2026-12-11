# Responses pipeline

Run the deterministic benchmark in release mode from the repository root.

```sh
cargo run --release --manifest-path benchmarks/responses-pipeline/Cargo.toml
```

The baseline reproduces the earlier conversion from the typed request envelope
to a JSON value, followed by serialization for transport. The candidate uses
`Model::stream` and writes the typed envelope directly. Both use the same
adapter, scripted transport and response decoder. The transport provides two
chunks of a fixed SSE exchange and consumes no provider credentials or quota.

Each sample starts after the input has been constructed and cloned. It includes
validation, request encoding, transport dispatch and drain through the terminal
stream event. The run checks that each path sends the same number of bytes and
alternates their order within a round. The three sizes use 200, 120 and 60
rounds, respectively. The output reports payload sizes plus p50, p95 and p99
latency in milliseconds.

Run on an otherwise idle host to compare revisions. These measurements cover
request preparation and a short scripted response on one thread. They do not
measure service latency, peak memory, concurrent streams or slow consumers.
