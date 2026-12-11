//! Known vendors, expressed as named constructors.
//!
//! The preset fixes the `generateContent` wire's vendor data — base `URL`,
//! provider id and the `x-goog-api-key` credential header — so the host supplies
//! only its API key, the model id and the capability descriptor.
//! [`GeminiGenerate`] stays available for proxies and
//! self-hosted endpoints.

use norte_core::{
    Capabilities, ModelRef, ProviderId, Result, WireFamily, operation::InferenceOperation as Op,
};
use norte_http::{
    AuthRequirement, Endpoint, Endpoints, HeaderName, VendorProfile, WireAdapter,
    vendor::{PresetRoute, WirePreset},
};

use crate::WIRE_GENERATE;
use crate::embed::GeminiEmbeddings;
use crate::generate::GeminiGenerate;

/// Provider id of `Google`.
const GOOGLE_PROVIDER: &str = "google";
/// Base `URL` of the `Google` `Generative Language` API.
const GOOGLE_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

/// The `Google` `Gemini` vendor profile.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or base `URL` is invalid.
pub fn gemini_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    gemini_preset()?.profile_with_key(api_key)
}

const ROUTES: &[PresetRoute<'static>] = &[
    PresetRoute::new(
        Endpoint::Inference,
        "models/{model}:streamGenerateContent?alt=sse",
        Some(Op::Generation),
    ),
    PresetRoute::new(
        Endpoint::InferenceBlocking,
        "models/{model}:generateContent",
        Some(Op::Generation),
    ),
    PresetRoute::new(
        Endpoint::CountTokens,
        "models/{model}:countTokens",
        Some(Op::CountTokens),
    ),
    PresetRoute::new(Endpoint::Models, "models", None),
];

/// Inspect public routes and authentication for the native service.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn gemini_preset() -> Result<WirePreset<'static>> {
    service_preset(WIRE_GENERATE, ROUTES)
}

/// Native Batch job routes and public authentication requirements.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn gemini_batch_preset() -> Result<WirePreset<'static>> {
    const BATCH: &[PresetRoute<'static>] = &[
        PresetRoute::new(Endpoint::BatchJobs, "batches", Some(Op::Batch)),
        PresetRoute::new(
            Endpoint::BatchSubmit,
            "models/{model}:batchGenerateContent",
            Some(Op::Batch),
        ),
        PresetRoute::new(Endpoint::BatchList, "batches", Some(Op::Batch)),
    ];
    service_preset("google.gemini.batch", BATCH)
}

/// Native embeddings routes and public authentication requirements.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn gemini_embeddings_preset() -> Result<WirePreset<'static>> {
    const EMBEDDINGS: &[PresetRoute<'static>] = &[
        PresetRoute::new(
            Endpoint::Embedding,
            "models/{model}:embedContent",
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
pub fn gemini_decisions_preset() -> Result<WirePreset<'static>> {
    const DECISIONS: &[PresetRoute<'static>] = &[PresetRoute::new(
        Endpoint::Decision,
        "decisions",
        Some(Op::Decision),
    )];
    service_preset("gemini.decisions", DECISIONS)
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

/// The service's default route map for a host-supplied profile.
#[must_use]
pub fn gemini_endpoints() -> Endpoints {
    ROUTES
        .iter()
        .map(|route| (route.endpoint, route.path.to_owned()))
        .collect()
}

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
    let profile = gemini_embeddings_preset()?.profile_with_key(api_key)?;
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
