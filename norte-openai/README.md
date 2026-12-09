# OpenAI-compatible wires

This crate owns the Responses and Chat Completions request/stream formats. Bind the host’s model, capabilities and profile to the appropriate surface; a compatible gateway can share a wire without sharing an identity or an endpoint table.

Responses input counting is a separate native operation. Batches consume uploaded JSONL files and return scoped output/error references; Files and Uploads are explicit operations, not implicit uploads on the generation path. Embeddings, media endpoints and realtime sessions have their own codecs. A Chat Completions profile does not automatically gain Responses-only routes.

To build an input file without sending anything, pass correlated `BatchItem`s to `batch::{chat_manifest, responses_manifest, embeddings_manifest, moderation_manifest}`. Each uses the same bound adapter and native request encoder as the direct call. Streaming fields are omitted; row selectors remain versioned even when the host overrides a direct route. The `_with_limit` variants apply a smaller byte budget to the complete JSONL (including newlines). Embeddings also enforce the native 50,000-input cap across all rows. A host that already has an uploaded file can still submit its `BatchInput` directly. See the [socket parity and limit fixtures](tests/batch_manifest.rs).

**Implementation and evidence:** [Chat encoder](src/chat/request.rs), [Responses adapter](src/responses/mod.rs), [native batch + input-count fixtures](tests/native_batch.rs), [media fixtures](tests/media_inference.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.

### Inspect configuration before binding credentials

`presets::openai_presets()` lists the configurable native surfaces. Each descriptor pairs a wire identity with its own relative routes, optional inference-operation association and typed quirks. Both Chat and Responses declare generation; only Responses declares Responses input counting. Models/discovery is a route, not a promise about any model. `presets::openrouter_preset()` describes compatible Chat, not every OpenAI-native service.

Call `surface.profile(auth)?` to validate the host-supplied credential method and materialize just that surface. Named generation and embedding constructors bind the same descriptors; they do not add Batch, media, or other sibling routes. OpenRouter attribution headers are public defaults on its Chat descriptor. If an application formerly used the Responses convenience constructor for Batch, bind `presets::openai_batch_preset()?.profile(auth)?` instead. A multi-surface host can explicitly compose or override routes on its own profile. An overridden HTTP route does not rewrite the versioned selector inside a Batch JSONL record.
