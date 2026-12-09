# Amazon Bedrock wires

Converse and ConverseStream share native messages, but the stream uses binary AWS EventStream framing, not SSE. A host selects the runtime endpoint, credentials and model reference.

Batch creation and lifecycle requests go to a control-plane profile. The caller supplies its IAM role and S3 locations; Norte does not turn an object-storage result prefix into an authenticated download. Native runtime input counting and Agent Runtime ranking are distinct operations.

**Implementation and evidence:** [Converse codec](src/converse/mod.rs), [ranking adapter](src/rerank.rs), [control-plane vs. runtime fixture](tests/native_batch.rs), [wire conformance tests](tests/conformance.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.
