//! Known vendors, expressed as named constructors.
//!
//! The preset fixes the `generateContent` wire's vendor data — base `URL`,
//! provider id and the `x-goog-api-key` credential header — so the host supplies
//! only its API key, the model id and the capability descriptor.
//! [`GeminiGenerate`] stays available for proxies and
//! self-hosted endpoints.

use norte_core::{Capabilities, ModelRef, ProviderId, Result, WireFamily};
use norte_http::{AuthScheme, Endpoint, Endpoints, VendorProfile, WireAdapter};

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
    let profile = VendorProfile::new(
        ProviderId::new(GOOGLE_PROVIDER)?,
        WireFamily::new(WIRE_GENERATE)?,
        GOOGLE_BASE,
    )?
    .with_endpoints(gemini_endpoints());
    Ok(profile.with_auth(AuthScheme::header("x-goog-api-key", api_key)))
}

/// The paths of the `Gemini` API, which a host can put on a profile of its own.
///
/// Gemini names the model in the path, so each path is a template: `{model}` is
/// replaced with the model id. Every resource the adapter can reach is here,
/// whatever wire the profile speaks.
#[must_use]
pub fn gemini_endpoints() -> Endpoints {
    [
        (
            Endpoint::Inference,
            "models/{model}:streamGenerateContent?alt=sse",
        ),
        (
            Endpoint::InferenceBlocking,
            "models/{model}:generateContent",
        ),
        (Endpoint::CountTokens, "models/{model}:countTokens"),
        (Endpoint::Embedding, "models/{model}:embedContent"),
        (Endpoint::BatchJobs, "batches"),
        (Endpoint::BatchSubmit, "models/{model}:batchGenerateContent"),
        (Endpoint::BatchList, "batches"),
        (Endpoint::Models, "models"),
    ]
    .into_iter()
    .map(|(endpoint, path)| (endpoint, path.to_owned()))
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
    let profile = gemini_profile(api_key)?;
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
