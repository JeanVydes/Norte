#![forbid(unsafe_code)]
#![doc = "The `Google` Gemini wire family.\n\nThe crate ships no model catalog and no vendor table: the host supplies a\n[`GenerationCapabilities`], a [`VendorProfile`] naming the endpoint and credentials, and a\n[`ModelRef`]. The adapter maps the neutral core onto the `generateContent` API in\nboth directions.\n\nGemini caches prompt prefixes implicitly, so the deterministic cache boundaries\nreconstruction computes are not sent as breakpoints; the request is still built\nbyte-stably so the implicit cache can hit (FR-CACHE). An explicit cached content\ncan also be created with [`GeminiGenerate::create_cached_content`] and referenced\non a turn through the `google.gemini:cachedContent` vendor extension. [`GeminiFiles`] adds the Files API as an optional [`norte_core::ProviderFiles`] port for hosts that durable-ize media.\n\n[`GenerationCapabilities`]: norte_core::GenerationCapabilities\n[`VendorProfile`]: norte_http::VendorProfile\n[`ModelRef`]: norte_core::ModelRef"]

pub mod batch;
mod token_count;
pub mod video;

/// Continuity interpreted by the Gemini adapter.
pub mod continuity;
/// The embeddings surface: `:embedContent` and `:batchEmbedContents`.
pub mod embed;
/// The Files API, as a [`norte_core::ProviderFiles`] port.
#[cfg(not(target_arch = "wasm32"))]
pub mod files;
/// The generateContent surface.
pub mod generate;
/// Helpers for reading and writing the wire bodies.
pub mod presets;

pub use continuity::GeminiContinuity;
pub use embed::{GeminiEmbeddings, Method};
#[cfg(not(target_arch = "wasm32"))]
pub use files::GeminiFiles;
pub use generate::GeminiGenerate;

/// The vendor-shared `HTTP` media port, re-exported for callers that wire the
/// `Gemini` adapter.
#[cfg(not(target_arch = "wasm32"))]
pub use norte_http::HttpMedia as GeminiMedia;

/// Wire family name of the `generateContent` API.
pub const WIRE_GENERATE: &str = "google.gemini";

/// Wire family name of the synchronous embeddings API.
pub const WIRE_EMBEDDINGS: &str = "google.gemini.embeddings";

/// Wire family name of the native Files API.
pub const WIRE_FILES: &str = "google.gemini.files";

/// Wire family name of Gemini's bounded Decisions surface.
pub const WIRE_DECISIONS: &str = "gemini.decisions";

/// Wire family name of the Gemini Live bidirectional API.
pub const WIRE_REALTIME: &str = "google.gemini.realtime";

/// Wire family name of the Cloud Veo long-running video API.
pub const WIRE_CLOUD_VEO: &str = "google.cloud-veo";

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

/// Native assessment protocol.
pub mod decision;

/// Native bidirectional inference protocol.
#[cfg(all(feature = "realtime", not(target_arch = "wasm32")))]
pub mod realtime;

mod assessment_usage;
