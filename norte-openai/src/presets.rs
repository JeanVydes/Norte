//! The native `OpenAI` vendor, as a named constructor: one per wire.
//!
//! Named constructors pair a protocol with the native vendor configuration.
//! Compatible hosts can supply their own [`norte_http::VendorProfile`] to [`norte_http::WireAdapter::new`],
//! using the routes of the adapter they bind. Endpoint availability
//! describes a configured route, not a capability of a particular model.

use norte_core::{Capabilities, EmbeddingCapabilities, ModelRef, Result};
use norte_http::{VendorProfile, WireAdapter};

use crate::chat::OpenAiChat;
use crate::embeddings::OpenAiEmbeddings;
use crate::responses::OpenAiResponses;

mod surfaces;
pub use surfaces::{
    openai_batch_preset, openai_chat_preset, openai_embeddings_preset, openai_media_preset,
    openai_presets, openai_responses_preset, openrouter_preset,
};

/// The `OpenAI` vendor profile for the Responses wire, bearer authentication.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or base `URL` is invalid.
pub fn openai_responses_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    openai_responses_preset()?.profile_with_key(api_key)
}

/// The `OpenAI` vendor profile for the `Chat Completions` wire, bearer
/// authentication.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or base `URL` is invalid.
pub fn openai_chat_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    openai_chat_preset()?.profile_with_key(api_key)
}

/// An `OpenAI` model over the Responses wire, the primary surface.
///
/// # Errors
///
/// Returns an error when the model id is invalid or the default `HTTP` client
/// cannot be built.
pub fn openai_responses(
    model: &str,
    api_key: impl Into<String>,
    capabilities: Capabilities,
) -> Result<OpenAiResponses> {
    let profile = openai_responses_profile(api_key)?;
    let reference = ModelRef::new(profile.provider.clone(), model.parse()?);
    <OpenAiResponses as WireAdapter>::new(reference, profile, capabilities)
}

/// An `OpenAI` model over the `Chat Completions` wire.
///
/// # Errors
///
/// Returns an error when the model id is invalid or the default `HTTP` client
/// cannot be built.
pub fn openai_chat(
    model: &str,
    api_key: impl Into<String>,
    capabilities: Capabilities,
) -> Result<OpenAiChat> {
    let profile = openai_chat_profile(api_key)?;
    let reference = ModelRef::new(profile.provider.clone(), model.parse()?);
    <OpenAiChat as WireAdapter>::new(reference, profile, capabilities)
}

/// The `OpenAI` vendor profile for the embeddings wire, bearer authentication.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or base `URL` is invalid.
pub fn openai_embeddings_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    openai_embeddings_preset()?.profile_with_key(api_key)
}

/// An `OpenAI` embedding model over the embeddings wire.
///
/// # Errors
///
/// Returns an error when the model id is invalid or the default `HTTP` client
/// cannot be built.
pub fn openai_embeddings(
    model: &str,
    api_key: impl Into<String>,
    capabilities: EmbeddingCapabilities,
) -> Result<OpenAiEmbeddings> {
    let profile = openai_embeddings_profile(api_key)?;
    let reference = ModelRef::new(profile.provider.clone(), model.parse()?);
    <OpenAiEmbeddings as WireAdapter>::new(reference, profile, capabilities)
}

/// The `OpenRouter` profile: the `Chat Completions` paths, under its own base
/// `URL` and with the attribution headers it asks for.
///
/// It speaks the `OpenAI` chat wire, so it starts from that wire's endpoints
/// instead of listing them again.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or base `URL` is invalid.
pub fn openrouter_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    openrouter_preset()?.profile_with_key(api_key)
}

#[cfg(test)]
mod tests {
    use norte_core::{Modality, Model};

    use super::*;
    use crate::{WIRE_CHAT, WIRE_EMBEDDINGS, WIRE_RESPONSES};
    use norte_http::Endpoint;

    fn capabilities() -> Capabilities {
        Capabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .build()
    }

    #[test]
    fn native_presets_resolve_named_routes_and_scope_counting_to_responses() -> Result<()> {
        for (profile, wire) in [
            (openai_chat_profile("fixture")?, WIRE_CHAT),
            (openai_embeddings_profile("fixture")?, WIRE_EMBEDDINGS),
            (openai_responses_profile("fixture")?, WIRE_RESPONSES),
        ] {
            let presets = openai_presets()?;
            let preset = presets
                .iter()
                .find(|preset| preset.wire().as_str() == wire)
                .expect("named surface");
            assert_eq!(profile.wire, *preset.wire());
            assert_eq!(profile.provider, *preset.provider());
            assert_eq!(profile.base_url, *preset.base_url());
            assert_eq!(
                profile.auth.headers()?[0].1.to_str().expect("auth"),
                "Bearer fixture"
            );
            assert_eq!(
                profile.endpoints,
                preset.profile(norte_http::AuthScheme::None).endpoints
            );
        }
        Ok(())
    }

    #[test]
    fn compatible_profiles_keep_their_routes_headers_and_host_overrides() -> Result<()> {
        let router = openrouter_profile("fixture")?;
        let model = ModelRef::new(router.provider.clone(), "host-only-model".parse()?);
        assert_eq!(router.provider.as_str(), "openrouter");
        assert_eq!(router.wire.as_str(), WIRE_CHAT);
        assert_eq!(
            router.auth.headers()?[0].1.to_str().expect("auth"),
            "Bearer fixture"
        );
        assert_eq!(
            router.headers.get("HTTP-Referer").map(String::as_str),
            Some("https://github.com/JeanVydes/Norte")
        );
        assert_eq!(
            router.headers.get("X-Title").map(String::as_str),
            Some("Norte")
        );
        assert_eq!(
            router.endpoints,
            openrouter_preset()?
                .profile(norte_http::AuthScheme::None)
                .endpoints
        );
        assert_eq!(router.endpoints.len(), 2);
        assert_eq!(router.base_url.as_str(), "https://openrouter.ai/api/v1");
        assert_eq!(
            router.endpoint_for(&model, Endpoint::Inference)?,
            "chat/completions"
        );
        assert!(router.endpoint_for(&model, Endpoint::Responses).is_err());
        assert!(router.endpoint_for(&model, Endpoint::BatchJobs).is_err());
        let customized = router.with_endpoint(Endpoint::Inference, "alternate/{model}/chat");
        assert_eq!(
            customized.endpoint_for(&model, Endpoint::Inference)?,
            "alternate/host-only-model/chat"
        );
        Ok(())
    }

    #[test]
    fn each_preset_builds_the_adapter_of_its_own_wire() {
        let responses =
            openai_responses("host-responses", "sk-test", capabilities()).expect("model");
        assert_eq!(responses.reference().provider.as_str(), "openai");
        assert_eq!(responses.reference().model.as_str(), "host-responses");

        let chat = openai_chat("host-chat", "sk-test", capabilities()).expect("model");
        assert_eq!(chat.reference().model.as_str(), "host-chat");
        assert_eq!(
            norte_http::WireAdapter::profile(&chat).wire.as_str(),
            WIRE_CHAT
        );
    }
}
