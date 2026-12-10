#![forbid(unsafe_code)]
#![doc = "The `OpenAI` wire family.\n\nThe crate ships no model catalog and no vendor table. The host supplies a\n[`Capabilities`] built from whatever source it trusts, a [`VendorProfile`] that\nnames the endpoint and credentials, and a [`ModelRef`] that names the model; any\n`OpenAI`-compatible endpoint is expressed by those three values alone. The\nadapter translates between the neutral core and the vendor wire in both\ndirections.\n\nFor generation, choose one of two independent surfaces; native batch, embeddings, decisions, moderation, media and optional realtime have their own ports:\n\n- [`OpenAiResponses`]: the Responses API, the primary surface.\n- [`OpenAiChat`]: the `Chat Completions` API, for wire-compatible vendors. [`OpenAiFiles`] adds the Files API as an optional [`norte_core::ProviderFiles`] port for hosts that durable-ize media; it is not part of the request path.\n\n[`Capabilities`]: norte_core::Capabilities\n[`VendorProfile`]: norte_http::VendorProfile\n[`ModelRef`]: norte_core::ModelRef\n\nThe native `OpenAI` vendor ships as presets, one per wire, in [`presets`]: [`presets::openai_responses`] and [`presets::openai_chat`]. Compatible vendors such as `OpenRouter` need none: they are a [`VendorProfile`] with a different base `URL`."]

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
pub use presets::{
    openai_chat, openai_chat_profile, openai_embeddings, openai_embeddings_profile,
    openai_responses, openai_responses_profile, openrouter_profile,
};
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

/// Builds a capability descriptor from host-supplied `JSON`.
///
/// The framework never carries a model table: the host reads this from its own
/// configuration, an endpoint, or provider documentation.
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

/// Native assessment protocol.
pub mod decision;
/// Native moderation protocol.
pub mod moderation;

/// Native bidirectional inference protocol.
#[cfg(all(feature = "realtime", not(target_arch = "wasm32")))]
pub mod realtime;

mod assessment_rows;

mod assessment_usage;
