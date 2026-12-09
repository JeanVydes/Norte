# Amazon Bedrock wires

Converse and ConverseStream share native messages, but the stream uses binary AWS EventStream framing, not SSE. A host selects the runtime endpoint, credentials and model reference.

Batch creation and lifecycle requests go to a control-plane profile. The caller supplies its IAM role and S3 locations; Norte does not turn an object-storage result prefix into an authenticated download. Native runtime input counting and Agent Runtime ranking are distinct operations.

**Implementation and evidence:** [Converse codec](src/converse/mod.rs), [ranking adapter](src/rerank.rs), [control-plane vs. runtime fixture](tests/native_batch.rs), [wire conformance tests](tests/conformance.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.

`presets::bedrock_presets(region)` returns the regional runtime and control-plane descriptors. Runtime supplies Converse and native counting; the control plane supplies Batch. Inspect their origins, routes and operation associations before supplying authentication to each `surface.profile(auth)`. They do not share credentials automatically, and a declared route says nothing about one model's capabilities.

The separate `bedrock_rerank_preset(region)` points to Agent Runtime. Runtime and Batch accept a regional Bedrock signature or a bearer API key; Agent Runtime accepts only the regional signature. The [AWS key restrictions](https://docs.aws.amazon.com/bedrock/latest/userguide/api-keys-use.html) distinguish services; Norte does not check the account’s IAM grants, role or model availability.
