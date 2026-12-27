//! Known vendors, expressed as named constructors.
//!
//! The preset fixes the `generateContent` wire's vendor data — base `URL`,
//! provider id and the `x-goog-api-key` credential header — so the host supplies
//! only its API key, the model id and the capability descriptor.
//! [`GeminiGenerate`](crate::GeminiGenerate) stays available for proxies and
//! self-hosted endpoints.

use norte_core::{ProviderId, Result, WireFamily, operation::InferenceOperation as Op};
use norte_http::{
    AuthRequirement, Endpoint, HeaderName,
    vendor::{PresetRoute, WirePreset},
};

use crate::{WIRE_DECISIONS, WIRE_FILES, WIRE_GENERATE};

/// Provider id of `Google`.
const GOOGLE_PROVIDER: &str = "google";
/// Base `URL` of the `Google` `Generative Language` API.
const GOOGLE_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

const STREAM_GENERATION: PresetRoute<'static> = PresetRoute::new(
    Endpoint::Inference,
    "models/{model}:streamGenerateContent?alt=sse",
    Some(Op::Generation),
);
const BLOCKING_GENERATION: PresetRoute<'static> = PresetRoute::new(
    Endpoint::InferenceBlocking,
    "models/{model}:generateContent",
    Some(Op::Generation),
);
const COUNT_TOKENS: PresetRoute<'static> = PresetRoute::new(
    Endpoint::CountTokens,
    "models/{model}:countTokens",
    Some(Op::CountTokens),
);
const MODELS: PresetRoute<'static> = PresetRoute::new(Endpoint::Models, "models", None);
const BATCH_JOBS: PresetRoute<'static> =
    PresetRoute::new(Endpoint::BatchJobs, "batches", Some(Op::Batch));
const BATCH_SUBMIT: PresetRoute<'static> = PresetRoute::new(
    Endpoint::BatchSubmit,
    "models/{model}:batchGenerateContent",
    Some(Op::Batch),
);
const BATCH_LIST: PresetRoute<'static> =
    PresetRoute::new(Endpoint::BatchList, "batches", Some(Op::Batch));
const ROUTES: &[PresetRoute<'static>] =
    &[STREAM_GENERATION, BLOCKING_GENERATION, COUNT_TOKENS, MODELS];
const BATCH_ROUTES: &[PresetRoute<'static>] = &[
    STREAM_GENERATION,
    BLOCKING_GENERATION,
    COUNT_TOKENS,
    MODELS,
    BATCH_JOBS,
    BATCH_SUBMIT,
    BATCH_LIST,
];
const FILE_ROUTES: &[PresetRoute<'static>] = &[
    PresetRoute::new(Endpoint::Files, "files", None),
    PresetRoute::new(Endpoint::Uploads, "upload/v1beta/files", None),
];

/// Inspect public routes and authentication for the native service.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn generate_content() -> Result<WirePreset<'static>> {
    service_preset(WIRE_GENERATE, ROUTES)
}

/// The native Files API, including its origin-relative resumable upload route.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn files() -> Result<WirePreset<'static>> {
    service_preset(WIRE_FILES, FILE_ROUTES)
}

/// Native generation and Batch routes required by the Gemini batch adapter.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn batch() -> Result<WirePreset<'static>> {
    service_preset(WIRE_GENERATE, BATCH_ROUTES)
}

/// Native embeddings routes and public authentication requirements.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn embeddings() -> Result<WirePreset<'static>> {
    const EMBEDDINGS: &[PresetRoute<'static>] = &[
        PresetRoute::new(
            Endpoint::Embedding,
            "models/{model}:embedContent",
            Some(Op::Embeddings),
        ),
        PresetRoute::new(
            Endpoint::BatchEmbedding,
            "models/{model}:batchEmbedContents",
            Some(Op::Embeddings),
        ),
        PresetRoute::new(Endpoint::Models, "models", None),
    ];
    service_preset("google.gemini.embeddings", EMBEDDINGS)
}

/// Native Decisions route and public authentication requirements.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn decision() -> Result<WirePreset<'static>> {
    const DECISIONS: &[PresetRoute<'static>] = &[PresetRoute::new(
        Endpoint::Decision,
        "decisions",
        Some(Op::Decision),
    )];
    service_preset(WIRE_DECISIONS, DECISIONS)
}

fn service_preset(
    wire: &str,
    routes: &'static [PresetRoute<'static>],
) -> Result<WirePreset<'static>> {
    Ok(WirePreset::new(
        ProviderId::new(GOOGLE_PROVIDER)?,
        WireFamily::new(wire)?,
        GOOGLE_BASE,
        routes,
    )?
    .with_auth_requirement(AuthRequirement::Header {
        name: HeaderName::new("x-goog-api-key")?,
    }))
}
