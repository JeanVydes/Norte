# Gemini wires

The generateContent adapter owns content roles, parts, tool declarations and streaming. Explicit cached content is provider-owned; implicit cache use is not guaranteed by sending the same prompt.

Developer API batch jobs can use inline requests or a Files reference. The batch preset includes the generateContent routes used to encode inline requests. Configure the Files and origin-relative Uploads routes with `presets::files`; the adapter keeps the administrative `files/{id}` name in one encoded route segment. A Cloud video operation has a different resource namespace and storage result; its identifiers are not interchangeable with Developer API batch names. Embeddings, full-request token counting, decision and Live session messages are separate surfaces.

**Implementation and evidence:** [GenerateContent adapter](src/generate/mod.rs), [batch/count fixtures](tests/native_batch.rs), [Cloud video fixtures](tests/video.rs), [duplex peer fixtures](../norte/tests/realtime_wires.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.
