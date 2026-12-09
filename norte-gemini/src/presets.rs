//! Known vendors, expressed as named constructors.
//!
//! The preset fixes the `generateContent` wire's vendor data — base `URL`,
//! provider id and the `x-goog-api-key` credential header — so the host supplies
//! only its API key, the model id and the capability descriptor.
//! [`GeminiGenerate`] stays available for proxies and
//! self-hosted endpoints.

use norte_core::operation::InferenceOperation as Op;
use norte_core::{Capabilities, ModelRef, ProviderId, Result, WireFamily};
use norte_http::vendor::{PresetAuth, PresetRoute as R, WirePreset};
use norte_http::{AuthScheme, Endpoint, Endpoints, VendorProfile, WireAdapter};

use crate::WIRE_GENERATE;
use crate::embed::GeminiEmbeddings;
use crate::generate::GeminiGenerate;

/// Provider id of `Google`.
const GOOGLE_PROVIDER: &str = "google";
/// Base `URL` of the `Google` `Generative Language` API.
const GOOGLE_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

const GENERATION: &[R<'static>] = &[
    R::new(
        Endpoint::Inference,
        "models/{model}:streamGenerateContent?alt=sse",
        Some(Op::Generation),
    ),
    R::new(
        Endpoint::InferenceBlocking,
        "models/{model}:generateContent",
        Some(Op::Generation),
    ),
    R::new(
        Endpoint::CountTokens,
        "models/{model}:countTokens",
        Some(Op::CountTokens),
    ),
    R::new(Endpoint::Models, "models", None),
];
const EMBEDDINGS: &[R<'static>] = &[R::new(
    Endpoint::Embedding,
    "models/{model}:embedContent",
    Some(Op::Embeddings),
)];
const BATCH: &[R<'static>] = &[
    R::new(Endpoint::BatchJobs, "batches", Some(Op::Batch)),
    R::new(
        Endpoint::BatchSubmit,
        "models/{model}:batchGenerateContent",
        Some(Op::Batch),
    ),
    R::new(Endpoint::BatchList, "batches", Some(Op::Batch)),
];
const DECISIONS: &[R<'static>] = &[R::new(Endpoint::Decision, "decisions", Some(Op::Decision))];
fn surface(wire: &str, routes: &'static [R<'static>]) -> Result<WirePreset<'static>> {
    WirePreset::new(
        ProviderId::new(GOOGLE_PROVIDER)?,
        WireFamily::new(wire)?,
        GOOGLE_BASE,
        routes,
    )?
    .with_authentication([PresetAuth::Header("x-goog-api-key")])
}
/// Credential-free generation surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn gemini_preset() -> Result<WirePreset<'static>> {
    surface(WIRE_GENERATE, GENERATION)
}
/// Credential-free embeddings surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn gemini_embeddings_preset() -> Result<WirePreset<'static>> {
    surface(WIRE_GENERATE, EMBEDDINGS)
}
/// Credential-free batch surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn gemini_batch_preset() -> Result<WirePreset<'static>> {
    surface("gemini.batch", BATCH)
}
/// Credential-free decisions surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn gemini_decisions_preset() -> Result<WirePreset<'static>> {
    surface("gemini.decisions", DECISIONS)
}
/// Bind the generation surface using a host-provided key.
/// # Errors
/// Rejects invalid profile data or a malformed credential header.
pub fn gemini_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    gemini_preset()?.profile(AuthScheme::header("x-goog-api-key", api_key))
}
/// Combined route dictionary for hosts composing custom profiles, not model capabilities.
#[must_use]
pub fn gemini_endpoints() -> Endpoints {
    [GENERATION, EMBEDDINGS, BATCH]
        .into_iter()
        .flatten()
        .map(|r| (r.endpoint, r.path.to_owned()))
        .collect()
}
mod planes;
pub use planes::{gemini_live_preset, vertex_veo_preset};
/// A `Gemini` model over the `generateContent` wire.
///
/// # Errors
///
/// Returns an error when the model id is invalid or the default `HTTP` client
/// cannot be built.
pub fn gemini(
    model: &str,
    api_key: impl Into<String>,
    capabilities: Capabilities,
) -> Result<GeminiGenerate> {
    let profile = gemini_profile(api_key)?;
    let reference = ModelRef::new(profile.provider.clone(), model.parse()?);
    <GeminiGenerate as WireAdapter>::new(reference, profile, capabilities)
}

/// A `Gemini` embedding model over the `google.gemini` wire.
///
/// # Errors
///
/// Returns an error when the model id is invalid or the default `HTTP` client
/// cannot be built.
pub fn gemini_embeddings(
    model: &str,
    api_key: impl Into<String>,
    capabilities: norte_core::EmbeddingCapabilities,
) -> Result<GeminiEmbeddings> {
    let profile =
        gemini_embeddings_preset()?.profile(AuthScheme::header("x-goog-api-key", api_key))?;
    let reference = ModelRef::new(profile.provider.clone(), model.parse()?);
    <GeminiEmbeddings as WireAdapter>::new(reference, profile, capabilities)
}

#[cfg(test)]
mod tests {
    use norte_core::{Modality, Model};

    use super::*;

    fn capabilities() -> Capabilities {
        Capabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .build()
    }

    #[test]
    fn gemini_targets_the_generate_content_base() {
        let profile = gemini_profile("AIza-test").expect("profile");
        assert_eq!(profile.provider.as_str(), "google");
        assert_eq!(profile.wire.as_str(), WIRE_GENERATE);
        assert_eq!(
            profile.base_url.as_str(),
            "https://generativelanguage.googleapis.com/v1beta"
        );
        let headers = profile.auth.headers().expect("headers");
        assert_eq!(headers[0].0.as_str(), "x-goog-api-key");
        assert_eq!(headers[0].1.to_str().expect("value"), "AIza-test");
    }

    #[test]
    fn gemini_builds_a_model_from_host_inputs() {
        let model = gemini("gemini-2.5-pro", "AIza-test", capabilities()).expect("model");
        assert_eq!(model.reference().provider.as_str(), "google");
        assert_eq!(model.reference().model.as_str(), "gemini-2.5-pro");
    }
}
