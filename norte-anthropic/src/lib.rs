#![forbid(unsafe_code)]
#![doc = "The `Anthropic` Messages wire family.\n\nThe crate ships no model catalog and no vendor table: the host supplies a\n[`Capabilities`], a [`VendorProfile`] naming the endpoint and credentials, and a\n[`ModelRef`]. The adapter maps the neutral core onto the Messages API in both\ndirections.\n\nPrompt caching is expressed with `cache_control` breakpoints on content blocks,\nplaced from the deterministic cache boundaries reconstruction computes, so the\ncached prefix is byte-stable across turns (FR-CACHE).\n\nStructured output uses `output_config.format` when the model accepts a JSON schema. [`AnthropicFiles`] adds the Files API as an optional [`norte_core::ProviderFiles`] port for hosts that durable-ize media.\n\n[`Capabilities`]: norte_core::Capabilities\n[`VendorProfile`]: norte_http::VendorProfile\n[`ModelRef`]: norte_core::ModelRef\n\nThe `Anthropic` vendor ships as a preset in [`presets::anthropic`], which fixes the base `URL`, the `x-api-key` credential and the required `anthropic-version`."]

/// Continuity interpreted by the Anthropic adapter.
pub mod continuity;
/// The Files API, as a [`norte_core::ProviderFiles`] port.
#[cfg(not(target_arch = "wasm32"))]
pub mod files;
/// Helpers for reading and writing the wire bodies.
pub mod json;
/// The Messages API surface.
pub mod messages;
pub mod presets;

pub use continuity::AnthropicContinuity;
#[cfg(not(target_arch = "wasm32"))]
pub use files::AnthropicFiles;
pub use messages::AnthropicMessages;

/// The vendor-shared `HTTP` media port, re-exported for callers that wire the
/// `Anthropic` adapter.
#[cfg(not(target_arch = "wasm32"))]
pub use norte_http::HttpMedia as AnthropicMedia;

/// Wire family name of the Messages API.
pub const WIRE_MESSAGES: &str = "anthropic.messages";

/// Builds a capability descriptor from host-supplied `JSON`.
///
/// # Errors
///
/// Returns a [`norte_core::Error::Codec`] error when the value does not
/// match the [`norte_core::Capabilities`] schema.
pub fn capabilities_from_json(
    value: &serde_json::Value,
) -> norte_core::Result<norte_core::Capabilities> {
    serde_json::from_value(value.clone())
        .map_err(|error| norte_core::Error::Codec(error.to_string()))
}
