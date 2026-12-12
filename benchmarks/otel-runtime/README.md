# OpenTelemetry SDK runtime benchmark

This standalone harness runs the production `OtelLayer` and `InstrumentedStream`
against scripted Norte events. It compares no instrumentation with a real
OpenTelemetry SDK tracer and meter provider backed by local in-memory exporters,
then exercises deliberately slow batch and failing simple local trace exporters,
plus normal, slow and failing metric exporters. No network,
provider credentials, or remote telemetry service is used.

Run from the repository root:

```sh
cargo run --release --manifest-path benchmarks/otel-runtime/Cargo.toml
```

The report separates per-operation pipeline latency from the explicit metric
flush and provider shutdown phases. The normal case uses a synchronous simple
span processor plus the SDK's in-memory span exporter and a periodic metrics
reader plus its in-memory exporter. Slow/failing cases use small local
`SpanExporter` and `PushMetricExporter` implementations. The slow trace exporter
runs behind the SDK batch processor, while the slow metric exporter is timed
only during explicit flush. The failing trace exporter uses the synchronous
simple processor. Failing exporters are checked not to turn a
successful model stream into an inference error.

This measures one scripted stream shape and the SDK's local exporter path. It
does not represent OTLP network export, a batch processor, production load,
queue saturation, cardinality growth, or a downstream collector. Deliberate
exporter failures are a fault-injection check, not a reliability score.

The latest recorded run is in
[`results-2026-12-12.txt`](results-2026-12-12.txt). The earlier run remains
available at [`results-2026-12-11.txt`](results-2026-12-11.txt) for comparison.
