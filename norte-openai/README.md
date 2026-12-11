# OpenAI-compatible wires

This crate owns the Responses and Chat Completions request/stream formats. Bind the host’s model, capabilities and profile to the appropriate surface; a compatible gateway can share a wire without sharing an identity or an endpoint table.

Responses input counting is a separate native operation. Batches consume uploaded JSONL files and return scoped output/error references; Files and Uploads are explicit operations, not implicit uploads on the generation path. Embeddings, media endpoints and realtime sessions have their own codecs. A Chat Completions profile does not automatically gain Responses-only routes.

To build an input file without sending anything, pass correlated `BatchItem`s to `batch::{chat_manifest, responses_manifest, embeddings_manifest, moderation_manifest}`. Each uses the same bound adapter and native request encoder as the direct call. Streaming fields are omitted; row selectors remain versioned even when the host overrides a direct route. The `_with_limit` variants apply a smaller byte budget to the complete JSONL (including newlines). Embeddings also enforce the native 50,000-input cap across all rows. A host that already has an uploaded file can still submit its `BatchInput` directly. See the [socket parity and limit fixtures](tests/batch_manifest.rs).

**Implementation and evidence:** [Chat encoder](src/chat/request.rs), [Responses adapter](src/responses/mod.rs), [native batch + input-count fixtures](tests/native_batch.rs), [media fixtures](tests/media_inference.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.

### Inspect configuration before binding credentials

`presets::openai_presets()` lists the configurable native surfaces. Each descriptor pairs a wire identity with its own relative routes, optional inference-operation association and typed quirks. Both Chat and Responses declare generation; only Responses declares Responses input counting. Models/discovery is a route, not a promise about any model. `presets::openrouter_preset()` describes compatible Chat, not every OpenAI-native service.

Use `surface.profile(auth)` to bind host credentials. Named constructors use
the same routes and headers as their presets. Batch and Media have their own
presets. The OpenRouter preset carries public attribution headers. A route
override does not change the versioned selector inside a Batch JSONL record.

### Remote Responses continuation

Use `OpenAiResponses::stream_with_options` with `ResponsesOptions` to request
storage for a response, then read its ID from a `ResponseMetadata` event. The
event also carries `provider_conversation_id` when the response envelope
provides a provider-managed conversation resource.
For a subsequent request pass either `PreviousResponseId` or `Conversation`
with just the new input. If the new input replies to tools, pass the earlier
assistant messages in `tool_call_history` to resolve native call IDs. The
adapter uses this history locally and sends only the new input. Instructions
are supplied for each request as needed. Native token counting also accepts
continuation through `count_with_options`.

Requests encode `store: false` by default. The host handles the lifetime of
remote identifiers and must follow the provider's actual retention contract.
In an authorized SubQ Savant 1.4 probe on 2026-12-11, a Responses call with
`store: false` still returned a conversation ID and two stored items; the
probe deleted that conversation. Norte now exposes that ID so the host can
continue or delete the resource. Do not treat `store: false` as a guarantee
that a provider stores no conversation data. See the [reproducible SubQ
observations](../../benchmarks/subq-conformance/README.md). A provider's
rejection, such as an expired response ID, is returned to the caller. [Provider continuation and
retention semantics](https://developers.openai.com/api/docs/guides/conversation-state?api-mode=responses)
and [local protocol fixtures](tests/responses_continuation.rs).
