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
exercise one `BatchResults<Source = JobRef, Output = Message>` consumer on
both Messages and Gemini inline generation jobs. Successful rows retain their
model origin; failed rows retain their IDs and native outcomes. A known empty
inline response yields `Items` with zero rows; `Snapshot` retains the job
phase and any external output reference. A snapshot is not an instruction to
poll or download.

An authorized OpenAI file body has a different source and row type: the host
obtains it through Files and binds the native JSONL decoder. If a Gemini result
cannot faithfully be represented as one message (for example, several
candidates sharing response-level usage), use the native records rather than
guessing how to allocate usage. The [projection fixtures](https://github.com/JeanVydes/Norte/blob/main/norte/tests/injected_ports/generation_edges.rs)
exercise this distinction. The host still owns S3 access and file materialization.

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
  preserves text and binary WebSocket messages; the selected protocol decides
  how to interpret them. The [public adapter fixture](https://github.com/JeanVydes/Norte/blob/main/norte/tests/realtime_wires/binary.rs)
  sends text and binary with identical bytes and round-trips non-UTF-8 binary
  against a local peer. This is not a browser/WebRTC or live-provider test.
  MCP retains its own [RPC supervision](https://github.com/JeanVydes/Norte/blob/main/norte-mcp/src/client/reader.rs)
  for request correlation, stdio framing, and shutdown.
* **Realtime output.** One `receive()` advances the session's single cursor.
  Audio events carry bytes and optional reported format together. The [native
  wire fixtures](https://github.com/JeanVydes/Norte/blob/main/norte/tests/realtime_wires.rs) check per-event PCM
  MIME/rate when Gemini supplies it and no inferred format on an OpenAI delta.
  Capture format is not inferred from microphone input settings. A [tool-call
  fixture](https://github.com/JeanVydes/Norte/blob/main/norte/tests/realtime_wires/codec.rs) checks replyable opaque
  IDs on both native protocols without replacing them with locally generated IDs.

## Reproduce a streaming conformance receipt

The [stream contract runner](https://github.com/JeanVydes/Norte/blob/main/norte-testing/tests/stream_contract.rs)
calls the same public `Model` port on Chat Completions and Messages. A local
HTTP peer sends scripted SSE, split either within a UTF-8 character or between
CR and LF. The public framer also receives those exact two slices: TCP itself
does not guarantee packet or read boundaries.

Each wire is checked twice at each split: a native stop yields the expected
text and exactly one normal finish; EOF before the stop preserves the text
and yields one decode error, not success. These are the declared default
termination rules of the two wires, not a rule for every protocol.

From the workspace root, with the locked dependencies available:

```sh
mkdir -p target/conformance
cargo test --locked -p norte-testing --test stream_contract -- --nocapture > target/conformance/stream.log &&
  grep '^{' target/conformance/stream.log > target/conformance/stream.json
git rev-parse HEAD
```

The single JSON record identifies the exercised runtime, OS, architecture,
scripted peer, wire and cases that passed. Keep it with the tested revision.
It does not measure throughput or certify provider behavior, browsers, WASI,
alternate termination quirks, or arbitrary UTF-8 splits.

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

## Limits of verification

* The workspace's stable test suite, pinned Clippy, Rust 1.85 compile check,
  and architecture guards complement the feature-specific tests. None
  constitutes live-provider certification.
* Live requests need separate host authorization, credentials and explicit
  intended operations. Loopback, recorded replies, browser execution and
  WASI execution are different forms of evidence; identify which was used.
