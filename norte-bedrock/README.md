# Amazon Bedrock wires

Converse and ConverseStream share native messages, but the stream uses binary AWS EventStream framing, not SSE. A host selects the runtime endpoint, credentials and model reference.

Batch creation and lifecycle requests go to a control-plane profile. The caller supplies its IAM role and S3 locations; Norte does not turn an object-storage result prefix into an authenticated download. Native runtime input counting and Agent Runtime ranking are distinct operations.

**Implementation and evidence:** [Converse codec](src/converse/mod.rs), [ranking adapter](src/rerank.rs), [control-plane vs. runtime fixture](tests/native_batch.rs), [wire conformance tests](tests/conformance.rs).

See [wire adapter conventions](../guide/src/reference/wire-conventions.md) for the boundary between a protocol codec, host configuration and shared transport.

`presets::converse(region)`, `presets::batch(region)`, and
`presets::rerank(region)` return credential-free descriptors for separate
Bedrock service planes. `presets::all(region)` returns all three. Compose each
through `VendorProfile::builder().preset(...)`, provide the host's AWS signing
configuration with `.auth(...)`, then build the service and model binding.
Runtime, control-plane and Agent Runtime credentials are configured
independently. A route declaration says nothing about one model's capabilities.
