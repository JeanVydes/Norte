#![forbid(unsafe_code)]
#![doc = "The `Anthropic` Messages wire family.\n\nThe crate ships no model catalog and no vendor table: the host supplies a\n[`GenerationCapabilities`], a [`VendorProfile`] naming the endpoint and credentials, and a\n[`ModelRef`]. The adapter maps the neutral core onto the Messages API in both\ndirections.\n\nPrompt caching is expressed with `cache_control` breakpoints on content blocks,\nplaced from the deterministic cache boundaries reconstruction computes, so the\ncached prefix is byte-stable across turns (FR-CACHE).\n\nStructured output uses `output_config.format` when the model accepts a JSON schema. [`AnthropicFiles`] adds the Files API as an optional [`norte_core::ProviderFiles`] port for hosts that durable-ize media.\n\n[`GenerationCapabilities`]: norte_core::GenerationCapabilities\n[`VendorProfile`]: norte_http::VendorProfile\n[`ModelRef`]: norte_core::ModelRef\n\nThe `Anthropic` vendor ships as a preset in [`presets::messages`], which declares the base `URL`, the `x-api-key` authentication requirement and the `anthropic-version` header; the host supplies the actual credential."]

pub mod batch;
mod token_count;

/// Continuity interpreted by the Anthropic adapter.
pub mod continuity;
/// The Files API, as a [`norte_core::ProviderFiles`] port.
pub mod files;
/// The Messages API surface.
pub mod messages;
/// Optional vendor route and authentication defaults, never a model catalog.
pub mod presets;

pub use continuity::AnthropicContinuity;
pub use files::AnthropicFiles;
pub use messages::AnthropicMessages;

/// The vendor-shared `HTTP` media port, re-exported for callers that wire the
/// `Anthropic` adapter.
#[cfg(not(target_arch = "wasm32"))]
pub use norte_http::HttpMedia as AnthropicMedia;

/// Wire family name of the Messages API.
pub const WIRE_MESSAGES: &str = "anthropic.messages";

/// Wire family name of the native Files API.
pub const WIRE_FILES: &str = "anthropic.files";

/// Builds a capability descriptor from host-supplied `JSON`.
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
