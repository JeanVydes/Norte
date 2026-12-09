# OpenAI-compatible wires

This crate owns the Responses and Chat Completions request/stream formats. Bind the host’s model, capabilities and profile to the appropriate surface; a compatible gateway can share a wire without sharing an identity or an endpoint table.

Responses input counting is a separate native operation. Batches consume uploaded JSONL files and return scoped output/error references; Files and Uploads are explicit operations, not implicit uploads on the generation path. Embeddings, media endpoints and realtime sessions have their own codecs. A Chat Completions profile does not automatically gain Responses-only routes.

**Implementation and evidence:** [Chat encoder](src/chat/request.rs), [Responses adapter](src/responses/mod.rs), [native batch + input-count fixtures](tests/native_batch.rs), [media fixtures](tests/media_inference.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.
