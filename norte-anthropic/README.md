# Anthropic Messages

The Messages adapter translates structured content, tool use and stream events. Cache breakpoints and continuity belong to this codec: preserving a replayable content block is not the same as reconstructing it from its displayed text.

Native Message Batches encode inline requests and correlate returned JSONL rows by custom ID, not by line position. The batch preset includes the Messages routes used to encode those requests. A successful row returns a core `Message` with usage, citations and scoped replay tokens; its Messages envelope keeps the provider ID, revision and stop details. Complete and streamed JSONL reads use the same decoder. An ended job may contain failed or expired items. The native input count is separate from streamed usage, and the Files API is an optional port using the profile's `Endpoint::Files` route.

**Implementation and evidence:** [Messages encoder](src/messages/request.rs), [continuity](src/continuity.rs), [batch and count fixture](tests/native_batch.rs), [Files tests](tests/files.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.
