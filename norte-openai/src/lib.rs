#![forbid(unsafe_code)]
#![doc = "The `OpenAI` wire family.\n\nThe crate ships no model catalog. The host supplies [`GenerationCapabilities`], a validated [`VendorProfile`], and a [`ModelBinding`] selected from a reusable [`ServiceBinding`]. The adapter translates neutral contracts to and from the selected wire.\n\nFor generation, [`OpenAiResponses`] implements the Responses API and [`OpenAiChat`] implements Chat Completions. Embeddings, media, files, batch, decisions, moderation and optional realtime expose specialized ports.\n\nCredential-free native service descriptors are available in [`presets`]. Materialize them through `VendorProfile::builder().preset(...)`, add host-owned credentials, then select a service and model binding. A compatible endpoint can use a manual profile with the same adapter.\n\n[`GenerationCapabilities`]: norte_core::GenerationCapabilities\n[`VendorProfile`]: norte_http::VendorProfile\n[`ServiceBinding`]: norte_http::ServiceBinding\n[`ModelBinding`]: norte_http::ModelBinding\n[`ModelRef`]: norte_core::ModelRef"]

pub mod batch;
pub mod media_inference;

/// The Chat Completions surface, for wire-compatible vendors.
pub mod chat;
/// Continuity interpreted by the `OpenAI` adapters.
pub mod continuity;
/// The embeddings surface, on its own wire.
pub mod embeddings;
mod endpoints;
/// The Files and Uploads APIs, as [`norte_core::ProviderFiles`] infrastructure.
pub mod files;
mod function_definition;
/// Helpers for reading and writing the wire bodies.
pub mod presets;
mod request_extensions;
/// The Responses API, the primary surface.
pub mod responses;
mod stream_shared;

pub use chat::OpenAiChat;
pub use continuity::OpenAiContinuity;
pub use embeddings::OpenAiEmbeddings;
pub use files::{OpenAiFiles, OpenAiUploads, UploadSession};
pub use responses::{OpenAiResponses, ResponsesContinuation, ResponsesOptions};

/// The vendor-shared `HTTP` media port, re-exported for callers that wire the
/// `OpenAI` adapters.
#[cfg(not(target_arch = "wasm32"))]
pub use norte_http::HttpMedia as OpenAiMedia;

/// Wire family name of the Responses API.
pub const WIRE_RESPONSES: &str = "openai.responses";

/// Wire family name of the `Chat Completions` API.
pub const WIRE_CHAT: &str = "openai.chat";

/// Wire family name of the embeddings API.
pub const WIRE_EMBEDDINGS: &str = "openai.embeddings";

/// Wire family name of the native batch control API.
pub const WIRE_BATCH: &str = "openai.batch";

/// Wire family name of the native Files and Uploads APIs.
pub const WIRE_FILES: &str = "openai.files";

/// Wire family name of the Images and Audio APIs.
pub const WIRE_MEDIA: &str = "openai.media";

/// Wire family name of the bounded Decisions API.
pub const WIRE_DECISIONS: &str = "openai.decisions";

/// Wire family name of the native Moderations API.
pub const WIRE_MODERATION: &str = "openai.moderations";

/// Wire family name of the native Realtime API.
pub const WIRE_REALTIME: &str = "openai.realtime";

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

/// Native assessment protocol.
pub mod decision;
/// Native moderation protocol.
pub mod moderation;

/// Native bidirectional inference protocol.
#[cfg(all(feature = "realtime", not(target_arch = "wasm32")))]
pub mod realtime;

mod assessment_rows;

mod assessment_usage;
