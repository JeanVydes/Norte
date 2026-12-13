#![forbid(unsafe_code)]
#![doc = "The Amazon Bedrock wire family: `Converse` and `ConverseStream`.
\nThe crate ships no model catalog and no vendor table. Bedrock serves many
models behind one wire, so what a model can do is the host's [`GenerationCapabilities`],
which model it is is a [`ModelRef`], and where and how to reach it is a
[`VendorProfile`] with a base `URL`, an endpoint and credentials (a Bedrock API
key, or AWS credentials the profile signs with).
\nThe streaming response is an AWS `EventStream`, a binary framing of headers
and a `JSON` payload, decoded by [`norte_http::eventstream`] before this crate
reads the `Converse` events from it.

[`GenerationCapabilities`]: norte_core::GenerationCapabilities
[`ModelRef`]: norte_core::ModelRef
[`VendorProfile`]: norte_http::VendorProfile"]

pub mod batch;

/// Continuity interpreted by the `Bedrock` adapter.
pub mod continuity;
/// The `Converse` surface: request encoding, stream decoding and its types.
pub mod converse;
/// Helpers for reading and writing the wire bodies.
pub mod presets;

pub use continuity::{BedrockContinuity, BedrockContinuityPayload};
pub use converse::BedrockConverse;

/// Wire family name of the `Converse` API.
pub const WIRE_CONVERSE: &str = "bedrock.converse";

/// Wire family name of the Bedrock Agent Runtime reranking API.
pub const WIRE_AGENT_RUNTIME_RERANK: &str = "bedrock.agent-runtime.rerank";

/// Wire family name of the Bedrock batch control plane.
pub const WIRE_BATCH: &str = "bedrock-batch";

/// Builds a capability descriptor from host-supplied `JSON`.
///
/// The framework never carries a model table: the host reads this from its own
/// configuration, an endpoint, or provider documentation.
///
/// # Errors
///
/// Returns a [`norte_core::Error::Codec`] error when the value does not
/// match the [`norte_core::GenerationCapabilities`] schema.
pub fn capabilities_from_json(
    value: &serde_json::Value,
) -> norte_core::Result<norte_core::GenerationCapabilities> {
    serde_json::from_value(value.clone())
        .map_err(|error| norte_core::Error::Codec(error.to_string()))
}

/// Native Agent Runtime ranking wire.
pub mod rerank;
