# Inference contract checks

A green build proves only the contracts it exercises. For each boundary below,
the acceptance condition describes what a caller should observe and where to
look for evidence. A local protocol fixture exercises the SDK, not a vendor's
current deployment, credentials or entitlement.

## Required contracts

| Boundary | Acceptance condition |
| --- | --- |
| Gemini resumable upload | A failed start preserves the HTTP failure and cannot start a transfer. Debug output does not disclose any part of a session URL. Finalization still requires a valid response. |
| Batch results | A provider-blind consumer reads correlated outcomes from different native exchanges through a narrow, typed port. Missing, malformed, failed and successful results are distinct. Validate the bound job and any locators before fetching; never silently perform host-owned storage I/O. |
| OpenAI Batch input | Typed preparation covers Responses, Chat, Embeddings and Moderations. A row reuses the corresponding native encoder, obeys native limits and preserves the supplied model. The canonical Batch row selector is not the host's transport path. Already-prepared file submissions remain possible. |
| Named presets | A caller can inspect the standard configuration independently of a particular model or executing adapter. Injected profiles, endpoints and credentials still work without using a preset. Different service planes do not silently acquire the same endpoints or signing configuration. |

The [Gemini Files fixtures](https://github.com/JeanVydes/Norte/blob/main/norte-gemini/tests/files.rs) run the ordinary
two-request protocol on loopback, assert a refused start reports the HTTP status with no
transfer and check both compact and pretty debug formatting.

The [Batch result fixtures](https://github.com/JeanVydes/Norte/blob/main/norte/tests/injected_ports/batch_results.rs)
use one consumer for a Messages job, an authorized OpenAI file body and a
Gemini operation. `Items` may contain correlated failures or be empty.
`Snapshot` carries the real job phase and any output reference when the
operation does not return inline rows; it is neither an empty result nor
an instruction to download. For an externally stored result, acquire the
body through the owning Files/storage client and bind the native row decoder
once at composition. This port does not provision, poll or fetch from S3.

The [OpenAI Batch manifest fixtures](https://github.com/JeanVydes/Norte/blob/main/norte-openai/tests/batch_manifest.rs)
capture direct Chat, Embeddings and Moderations HTTP requests on loopback and
compare their payloads to the typed JSONL rows. Chat Batch omits stream-only
controls; host transport overrides cannot rewrite a row's native selector.
Embedding input count is bounded across rows, not only per request. The
[Responses fixtures](https://github.com/JeanVydes/Norte/blob/main/norte-openai/tests/native_count.rs) cover its
canonical request preparation. These are encoder checks, not submissions to
the OpenAI service.

The [OpenAI surface fixtures](https://github.com/JeanVydes/Norte/blob/main/norte-openai/tests/preset_surfaces.rs)
inspect route metadata without binding a model, then bind a custom
deployment, route and typed quirk to the usual adapter. The
[Bedrock plane fixture](https://github.com/JeanVydes/Norte/blob/main/norte-bedrock/tests/preset_planes.rs)
distinguishes the regional runtime and Batch control plane. A surface's
route metadata is not an authorization or a per-model capability.

## Boundaries that stay distinct

* **Persisting a job.** A [job reference](https://github.com/JeanVydes/Norte/blob/main/norte-core/src/operation/job.rs)
  identifies an operation, host provider ID, optional host scope and opaque
  job ID. Assign different stable host scopes to independently addressed job
  collections, even when the provider and account are the same. Wires that
  address the *same* logical collection can share its scope. A missing scope
  does not identify a wire: persist the host adapter binding for recovery.
  The collection fixture in the linked job module restores the persisted
  four-field reference and distinguishes equal IDs in two such namespaces.
  No wire enum or new serialized reference format is required.
* **Lifecycle and storage.** A submitter has native input; a poller only needs
  [`BatchControl`](https://github.com/JeanVydes/Norte/blob/main/norte-core/src/batch/control.rs). A caller may erase
  the submission type without giving up pagination or cancellation. Owning a
  job reference does not grant read access to a storage bucket.
* **Duplex transport.** The [native socket](https://github.com/JeanVydes/Norte/blob/main/norte-http/src/duplex.rs)
  delivers bounded text and binary messages to the owning codec. The
  [external wire fixture](https://github.com/JeanVydes/Norte/blob/main/norte/tests/realtime_wires/binary.rs)
  implements the public contract and echoes both opcodes, including arbitrary
  binary bytes. OpenAI and Gemini apply their own UTF-8 and JSON validation.
* **Realtime output.** The [socket fixtures](https://github.com/JeanVydes/Norte/blob/main/norte/tests/realtime_wires.rs)
  check that each audio event carries its reported MIME type and sample rate
  when available. [Tool call fixtures](https://github.com/JeanVydes/Norte/blob/main/norte/tests/realtime_wires/codec.rs)
  cover native opaque identifiers used to reply to a call.
* **Fragmented HTTP streams.** [Native wire fixtures](https://github.com/JeanVydes/Norte/blob/main/norte-testing/tests/stream_contract.rs)
  exercise fragmented events and termination through the production adapter
  paths. [SSE decoder tests](https://github.com/JeanVydes/Norte/blob/main/norte-http/tests/unit/sse_tests.rs)
  cover mixed line endings, valid split UTF-8, malformed bytes and frame limits.
* **Replay.** [Responses loopback fixtures](https://github.com/JeanVydes/Norte/blob/main/norte-openai/tests/responses_continuation.rs)
  cover distinct encrypted reasoning items, terminal tool identity, remote
  continuation and rejection of foreign-scope continuity. [Gemini generation
  fixtures](https://github.com/JeanVydes/Norte/blob/main/norte/tests/injected_ports/generation_edges.rs) exercise
  accumulation and bounded replay of Batch results.

## Measuring Batch preparation

Run the [local serialization probe](https://github.com/JeanVydes/Norte/blob/main/norte-core/tests/batch_preflight.rs)
to compare equal escaped UTF-8 requests under the same byte limit. It times
both paths in alternating order at 1, 100 and 1,000 rows and emits the raw
rounds as CSV:

```sh
cargo test --locked -p norte-core --test batch_preflight -- --ignored --nocapture
```

The bounded writer checks the serialized size **without retaining an output
buffer**. It still visits the request and still enforces the byte cap before
native preparation; native output is bounded independently. The old-style
buffer's cumulative lengths and maximum single-row capacity are not process
RSS, total allocator traffic or network latency. Performance is informative,
not a CI timing threshold.

## Measuring Responses

The [deterministic Responses pipeline benchmark](https://github.com/JeanVydes/Norte/tree/main/benchmarks/responses-pipeline)
compares the previous intermediate JSON value with the typed production path.
It reports latency percentiles for the full local request and response path
through an injected transport.

## Final-phase evidence (2026-12-11)

The [native HTTP loopback workload](../../../benchmarks/http-loopback) drives
the public Responses adapter and default HTTP client through a local TCP
server. It measures four conversation sizes, preserves all 31 per-size timing
samples, counts encoder allocation requests and records process RSS/HWM.
The [paired comparison](../../../benchmarks/http-loopback/results/paired-2026-12-11.md)
shows identical encoder allocation counts and noisy timing: it does not
establish a speedup. RSS/HWM and allocation requests are distinct metrics.
The [OpenTelemetry wrapper sample](../../../benchmarks/otel-overhead-2026-12-11.txt)
measures the local stream wrapper and event observation only; it does not
include an OpenTelemetry SDK provider, exporter, or network.

The [parser fuzz campaign](../../../benchmarks/fuzz) ran all seven fuzz targets
for 20,000 cases each, with no crash. Its starting seed archive and summary
runner are checked in so the run does not depend on ignored local corpus files.

The runtime matrix compiled all workspace libraries with all features for
`wasm32-unknown-unknown` and `wasm32-wasip2`. Browser Fetch tests ran in
headless Chrome: two `norte-http` tests and one provider-blind Voyage ranking
test passed against local peers. The WASI ranking fixture passed through
Wasmtime against a local peer. These verify the exercised paths, not all SDK
operations or provider CORS behavior.

The [SubQ live observations](../../../benchmarks/subq-conformance) were made
against the official API with synthetic inputs and pinned model IDs. Chat,
Responses, Files and Decisions each passed the recorded case; Responses
conversation continuation and file lifecycle resources were cleaned up. The
report lists untested features and avoids extending one account's observations
to other models or deployments.

## Limits of verification

* The workspace's stable test suite, pinned Clippy, Rust 1.85 compile check,
  and architecture guards complement the feature-specific tests. None
  constitutes live-provider certification.
* Live requests need separate host authorization, credentials and explicit
  intended operations. Loopback, recorded replies, browser execution and
  WASI execution are different forms of evidence; identify which was used.
