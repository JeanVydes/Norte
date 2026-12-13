# Changelog

All notable changes to Norte are recorded here using
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). The workspace crates
share one version. This file describes the `0.1.0` candidate against
the earlier `0.0.1` crates.io line; it does not promise that every 0.x API is
stable.

## [0.1.0] - 2026-12-13

First consolidated release of the current Norte SDK architecture.

### Added

- A consistent public composition path: build a `VendorProfile`, choose its
  transport in `ServiceBinding`, bind the host's model ID with `bind_model`,
  then construct the operation-specific adapter. Provider and wire identity,
  credentials, capabilities and model identity stay separate.
- Typed contracts for generation, embeddings, ranking, decisions, files,
  moderation, media, native Batch, and Realtime. The [operation matrix](guide/src/reference/inference.md)
  lists adapter and runtime coverage with evidence and explicit limitations.
- Streaming events, bounded accumulation, partial recovery, usage reporting,
  and wire-scoped continuity. Provider response or conversation IDs remain
  distinct from host session identity and are surfaced for host-controlled
  continuation and cleanup where an adapter supports them.
- Native file and upload operations, Batch submission and lifecycle contracts,
  embeddings, reranking, decisions, multimedia operations and Realtime surfaces
  in their applicable provider adapters.
- Credential-free service preset descriptors that can be inspected and applied
  through the same profile builder as manual configuration. Presets do not
  supply secrets, model IDs, transport clients or per-model capability claims.
- Optional OpenTelemetry operation and HTTP instrumentation through
  `norte-otel`. Exporter providers, flushing and shutdown remain host-owned.
- Serde support across the public semantic type system and feature-gated
  Schemars `JsonSchema` implementations for supported public types. Enable the
  existing `schema` feature to use schema generation; Schemars is not a required
  dependency of the core contracts.
- A compiled cookbook and Rust 1.85 MSRV. Browser and WASI target and runtime
  evidence is scoped to the verified request shapes in the matrix; it does not
  imply universal provider or operation support.

### Changed

- Operation support is declared through operation-specific capability
  descriptors rather than a single generation descriptor. `Capabilities` is
  replaced by `GenerationCapabilities`; other operations use
  `OperationCapabilities` and `OperationSupport`.
- `Quirks` is a `BTreeSet<Quirk>` alias. Set operations are used directly;
  `contains` accepts `&Quirk` and iteration yields references.
- `SseDecoder::push` returns `Vec<Result<SseEvent>>`, so malformed frames are
  explicit. Callers process each result and call `finish()` at EOF.
- Realtime audio events carry their wire-reported audio format. A session owner
  reads the single receive stream; send capabilities can be cloned separately.
- Batch lifecycle control, native submission and typed outcomes use the
  distinct `BatchControl`, `NativeBatch` and `BatchResults` contracts.
- The `shell` tool permits an unbounded timeout only when
  `ShellLimits::allow_indefinite` is enabled. Its default is `true`; hosts that
  require bounded execution must set it to `false` or reject such requests.
- HTTP transport, browser Fetch and WASI Preview 2 have distinct runtime
  constraints. Built-in browser and WASI transports reject multipart and
  streamed-upload requests; browser transport behavior also depends on CORS.
- `norte-testing` remains a reusable public library with scripted models,
  fixture replay, request probes and conformance helpers. Its consumers do not
  need the provider adapters used by this repository's cross-adapter tests.

### Breaking changes and migration

- Replace `VendorProfile::new` and its fluent setters with
  `VendorProfile::builder()`. Replace adapter `.with_transport(...)` with the
  transport selected once in `ServiceBinding::builder(profile)`.
- Bind model IDs through `ServiceBinding::bind_model`. Constructors for
  model-bound adapters now take `ModelBinding` and an operation-specific
  capability descriptor. See the complete adapter inventory in the
  [public API migration guide](guide/src/reference/public-api-migration.md).
- Replace the generation-only `Capabilities` type with
  `GenerationCapabilities`. Declare non-generation operations with their own
  support contracts; do not infer model support from its name.
- Replace authenticated profile-returning preset calls with credential-free
  `WirePreset` descriptors passed to `.preset(...)`, then add authentication
  through the normal host-controlled builder.
- Replace exhaustive matches on `RealtimeEvent::Audio` with the new
  `{ bytes, format }` fields and read frames with `RealtimeSession::receive`;
  `DetailedRealtimeFrame` and `receive_detailed` have been removed.
- Update callers of `SseDecoder::push` to handle each returned frame result.
- Public types with builder-validated invariants are no longer constructible
  through public struct fields. Use their builders and getters. Serde
  deserialization validates structural constraints.
- Typed tool declarations and derived tool schemas require the `schema`
  feature. Dynamic `AnyFunction` implementations may provide an explicit
  borrowed JSON schema without enabling Schemars.
- Update Batch integrations to use the distinct lifecycle, submission and
  results contracts, and update quirk consumers for the `BTreeSet` alias.

Before adopting `0.1.0`, review the migration guide and compile the consumer
against the new version. The SDK does not own application session storage,
conversation history, tool authorization, automatic tool execution, model
selection or provider account lifecycle.

The previous `0.0.1` crate versions remain immutable on crates.io. This section
records the consolidated SDK's current public surface; it is not a promise that
all earlier package layouts or names remain workspace members.

The `0.0.1` development notes from the accepted baseline are preserved in the
[historical changelog snapshot](https://github.com/JeanVydes/Norte/blob/b2f1e2519591c10130562a68f256a325b65fc53d/CHANGELOG.md).
