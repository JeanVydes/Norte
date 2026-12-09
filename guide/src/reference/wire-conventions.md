# Adding a wire adapter

A wire is a network contract, not a model name or a company registration. Start with the request, response and lifecycle you need to represent. A host owns the model reference, declared capabilities, credentials, transport and account scope. An adapter translates those values into the native exchange; it does not discover a model, choose a vendor from its ID or silently substitute another operation.

## Where a change belongs

| Change | Owner | Example |
| --- | --- | --- |
| A shared capability identifier or execution value | `norte-types` | Operation, transport, modality, job action and phase. Core reexports preserve source compatibility. |
| A meaning callers can rely on across implementations | Neutral domain in `norte-core` | A batch item has its own correlation key and outcome, distinct from job status. |
| Moving bytes, signing requests or enforcing a common resource bound | `norte-http` | A file-job exchange can share transport and scope checks without sharing provider JSON. |
| A native route, field spelling, event type, error envelope or cursor | The crate implementing that protocol | [Messages batches](https://github.com/JeanVydes/Norte/blob/main/norte-anthropic/src/batch/mod.rs) post inline messages; [OpenAI batches](https://github.com/JeanVydes/Norte/blob/main/norte-openai/src/batch/mod.rs) reference an uploaded file. |
| Inputs for a particular deployment | Host configuration | A compatible gateway needs its own origin, routes, keys and declared capabilities, not a new provider switch. |
| A common call site | The optional facade or application composition | [Native batch fixtures](https://github.com/JeanVydes/Norte/blob/main/norte/tests/batch_wires.rs) bind a protocol implementation once. |

If an existing wire is genuinely compatible, use that adapter. A small, documented field or envelope difference can be a typed profile quirk. If the submission, framing or lifecycle differs, write a protocol codec instead of multiplying flags. A new feature does not need a new crate when an existing wire already owns its protocol. Conversely, do not move provider vocabulary into core to make two adapters look identical.

## Trace one request before writing the next

1. **Bind the port.** Use the narrow trait the caller needs. Keep model IDs caller-supplied. A preset can name a published origin, auth scheme and route; that is not evidence that every model or account supports the operation.
2. **Validate before I/O.** Check the model and file/job ownership, endpoint, source representation and limits that apply to this request. Keep operation-specific rules beside the encoding they protect. Use the configured transport; do not create a hidden client or follow remote result URLs with provider credentials.
3. **Decode without inventing data.** Preserve native IDs, order, counts when present and remote states where meaningful. Missing usage is not zero; a count is not billing; a cancellation acknowledgment is not a cancelled job. Framing matters: [Bedrock Converse](https://github.com/JeanVydes/Norte/blob/main/norte-bedrock/src/converse/mod.rs) does not use the same parser as an SSE stream.
4. **Test the seam that changed.** For a codec, use a stable provider-shaped example. For HTTP, point the real adapter at loopback or inject a recording transport: assert request method, path and body *and* the normalized result. Include a malformed reply or unsupported input; when validation is local, assert no request was sent. Use deterministic socket peers for duplex session semantics. Real keys, paid calls and model catalogs are not prerequisites.
5. **Document the limits beside the code.** Name what the adapter sends, what comes back, what it will reject, and where its fixtures live. Distinguish a tested wire shape from a live service certification; never promise support merely because a sibling protocol implements it.

Keep file structure proportional. A multi-surface crate such as [Gemini](https://github.com/JeanVydes/Norte/blob/main/norte-gemini/README.md) needs separate protocol modules. A compact single-surface adapter such as [Stability](https://github.com/JeanVydes/Norte/blob/main/norte-stability/README.md) does not need empty request/response modules just to match it. Read [Choosing an inference operation](inference.md) for the host-facing port and capability vocabulary.

## Binding a preset without a provider registry

Optional presets live with their wire. Inspect `authentication()`, `default_headers()`, `quirks()` and `routes()` without secrets. A route's `operations()` describes protocol associations, not whether a model or account may use it. Only public static headers belong here (for example, Anthropic's version); the application supplies credentials separately. A profile built directly by the host needs no preset.

```rust,ignore
let batch = norte::openai::presets::openai_batch_preset()?;
let profile = batch.profile(norte::http::AuthScheme::bearer(key_from_host))?
    .with_endpoint(norte::http::Endpoint::BatchJobs, "gateway/jobs");
// Use this profile with OpenAiBatch and the host's transport.
```

**Migration:** `WirePreset::profile(auth)` is now fallible: propagate `?` for unsupported auth methods or malformed HTTP credential headers. Named Chat, Responses, Messages, Generate and embedding constructors bind only the corresponding surface. If code used a generation profile only to reach another protocol, bind the operation-specific preset instead (e.g. `anthropic_batch_preset`, `gemini_batch_preset`, `openai_images_preset`). Hosts intentionally exposing multiple resources can still compose their own endpoint maps using the existing `*_endpoints()` helpers. Files/Uploads resource paths remain in their native file adapters; operation-specific profiles do not rewrite Batch manifest row selectors.

System One and compatible SubQ reuse the decision wire, as do indexed ranking deployments with explicit envelope quirks. Gemini Live and regional Vertex video do not share the Developer REST base, and Bedrock Converse, Batch and Agent Runtime reranking bind different origins. See the [cross-wire fixture](https://github.com/JeanVydes/Norte/blob/main/norte/tests/preset_contracts.rs) for checked endpoint resolution and rejected auth examples. These fixtures do not contact those services.

## Typed boundary, not arbitrary JSON

Represent known request/response envelopes, discriminated answers, native event types and numeric limits with Rust structs and enums and Serde derives. Decode successful bounded HTTP bodies directly into a concrete response type; never edit a JSON tree merely to toggle streaming. A missing required field, invalid probability, and a remote refusal are different outcomes. Maps keyed by submitted item IDs or native labels are typed collections, not arbitrary documents. Unrecognized usage metadata, tool argument/schema definitions, explicitly opaque native events and the caller’s own structured evidence are the intentional open boundaries; keep these bounded and document their ownership. Do not serialize an entire tree merely to deserialize it again.

## Cross-workstream review

1. **Locate the owner before splitting the work.** Trace a comparable path in OpenAI, Anthropic or Gemini from the public port to the native codec. Name the actual symbols and other callers. The integrator assigns shared types, encoders and endpoints to one writer; other workstreams consume them. If introducing a boundary, include the closest existing alternative and a concrete reason it cannot represent the new behavior. For a new workspace crate, review that dependency boundary in the same change as its assignment in the architecture check; third-party protocols do not require such registration.
2. **Distinguish meaning from representation.** The same neutral meaning maps to the same core contract. The same native format within a wire uses one DTO or codec; different native formats may each map to the same core type. For example, Batch owns the Anthropic job/item wrapper, not a second copy of the Messages payload inside it. An inbound completed message and an outbound request or stream delta are not the same DTO merely because each is called a message. Do not put native field names in core or assessment-specific text policy in HTTP. Document the extent and bound of any truly opaque remainder instead of hiding known fields inside it.
3. **Test the actual extension point.** A host may supply any model identity, a custom profile with route overrides and an independent protocol without editing Norte. Implement an actual custom port or codec outside its defining crate and exercise the public calling path. Include compatible-wire reuse and a fixture for a genuinely different envelope. A preset is optional configuration, not a factory required for execution; configured routes are not per-model capabilities, and separate service planes may require distinct origins and auth.
4. **Accept the combined change, not individual green slices.** One integrator reviews the complete workspace diff against the agreed base, including new files, for duplicated meanings, selectors by provider name, known fields left as JSON, and protocol policy in the wrong layer. For repeated findings, inspect sibling operations, record the guard that would catch the issue next time, and add a regression fixture where possible. Report evidence against the actual commit or explicitly state that sources were uncommitted.

**Executable evidence:** `bash scripts/check-dependencies.sh` checks reviewed workspace crate boundaries and resolved normal dependencies (all features and targets), with an isolated Cargo fixture that introduces prohibited edges. `python3 -B scripts/check_layer_ownership.py --minimal-consumer` checks that `http,testing` without defaults pulls in no concrete adapter, then runs the custom wire on loopback. These checks do not prove semantic equivalence of DTOs or fidelity to a live service; those require source review and protocol fixtures.
