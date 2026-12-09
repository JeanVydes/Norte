//! The native `OpenAI` vendor, as a named constructor: one per wire.
//!
//! Named constructors pair a protocol with the native vendor configuration.
//! Compatible hosts can supply their own [`norte_http::VendorProfile`] to [`norte_http::WireAdapter::new`],
//! using [`openai_endpoints`] as a starting point. Endpoint availability
//! describes a configured route, not a capability of a particular model.

use norte_core::{Capabilities, EmbeddingCapabilities, ModelRef, ProviderId, Result, WireFamily};
use norte_http::{AuthScheme, Endpoint, Endpoints, VendorProfile, WireAdapter};

use crate::chat::OpenAiChat;
use crate::embeddings::OpenAiEmbeddings;
use crate::responses::OpenAiResponses;
use crate::{WIRE_CHAT, WIRE_EMBEDDINGS, WIRE_RESPONSES};

/// Provider id of `OpenAI`.
const OPENAI_PROVIDER: &str = "openai";
/// Base `URL` of the `OpenAI` API.
const OPENAI_BASE: &str = "https://api.openai.com/v1";

type Route = (Endpoint, &'static str);

const COMPATIBLE: &[Route] = &[
    (Endpoint::Inference, "chat/completions"),
    (Endpoint::Responses, "responses"),
    (Endpoint::Embedding, "embeddings"),
    (Endpoint::Models, "models"),
];
const NATIVE: &[Route] = &[
    (Endpoint::BatchJobs, "batches"),
    (Endpoint::ImageGeneration, "images/generations"),
    (Endpoint::ImageEditing, "images/edits"),
    (Endpoint::SpeechRecognition, "audio/transcriptions"),
    (Endpoint::SpeechTranslation, "audio/translations"),
    (Endpoint::SpeechSynthesis, "audio/speech"),
    (Endpoint::Realtime, "realtime"),
];
const RESPONSES_ONLY: &[Route] = &[(Endpoint::CountTokens, "responses/input_tokens")];

fn routes(groups: &[&[Route]]) -> Endpoints {
    groups
        .iter()
        .flat_map(|group| group.iter().map(|&(key, path)| (key, path.to_owned())))
        .collect()
}

/// The `OpenAI` vendor profile for the Responses wire, bearer authentication.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or base `URL` is invalid.
pub fn openai_responses_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    openai_profile_on(WIRE_RESPONSES, RESPONSES_ONLY, api_key)
}

/// The `OpenAI` vendor profile for the `Chat Completions` wire, bearer
/// authentication.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or base `URL` is invalid.
pub fn openai_chat_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    openai_profile_on(WIRE_CHAT, &[], api_key)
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
    openai_profile_on(WIRE_EMBEDDINGS, &[], api_key)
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

fn openai_profile_on(
    wire: &str,
    wire_routes: &[Route],
    api_key: impl Into<String>,
) -> Result<VendorProfile> {
    Ok(VendorProfile::new(
        ProviderId::new(OPENAI_PROVIDER)?,
        WireFamily::new(wire)?,
        OPENAI_BASE,
    )?
    .with_endpoints(routes(&[COMPATIBLE, NATIVE, wire_routes]))
    .with_auth(AuthScheme::bearer(api_key)))
}

/// The base routes for compatible profiles, including [`openrouter_profile`].
///
/// These are not the union of the native vendor's endpoints. Native-only
/// routes belong to the corresponding named profiles; a compatible host can
/// opt in to a route explicitly with [`VendorProfile::with_endpoint`].
#[must_use]
pub fn openai_endpoints() -> Endpoints {
    routes(&[COMPATIBLE])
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
    let profile = VendorProfile::new(
        ProviderId::new("openrouter")?,
        WireFamily::new(WIRE_CHAT)?,
        "https://openrouter.ai/api/v1",
    )?;
    let profile = profile.with_endpoints(openai_endpoints());
    Ok(profile
        .with_auth(AuthScheme::bearer(api_key))
        .with_header("HTTP-Referer", "https://github.com/JeanVydes/Norte")
        .with_header("X-Title", "Norte"))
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

    const EXPECTED_BASE: &[Route] = &[
        (Endpoint::Inference, "chat/completions"),
        (Endpoint::Responses, "responses"),
        (Endpoint::Embedding, "embeddings"),
        (Endpoint::Models, "models"),
    ];

    #[test]
    fn native_presets_resolve_named_routes_and_scope_counting_to_responses() -> Result<()> {
        for (profile, wire, count_path) in [
            (openai_chat_profile("fixture")?, WIRE_CHAT, None),
            (openai_embeddings_profile("fixture")?, WIRE_EMBEDDINGS, None),
            (
                openai_responses_profile("fixture")?,
                WIRE_RESPONSES,
                Some("responses/input_tokens"),
            ),
        ] {
            let model = ModelRef::new(profile.provider.clone(), "from-host".parse()?);
            assert_eq!(profile.wire.as_str(), wire);
            assert_eq!(profile.provider.as_str(), "openai");
            assert_eq!(
                profile.auth.headers()?[0].1.to_str().expect("auth"),
                "Bearer fixture"
            );
            for &(key, expected) in EXPECTED_BASE.iter().chain(&[
                (Endpoint::ImageGeneration, "images/generations"),
                (Endpoint::ImageEditing, "images/edits"),
                (Endpoint::SpeechRecognition, "audio/transcriptions"),
                (Endpoint::SpeechTranslation, "audio/translations"),
                (Endpoint::SpeechSynthesis, "audio/speech"),
                (Endpoint::Realtime, "realtime"),
            ]) {
                assert_eq!(profile.endpoint_for(&model, key)?, expected);
            }
            assert_eq!(profile.collection_route(Endpoint::BatchJobs)?, "batches");
            assert_eq!(profile.base_url.as_str(), "https://api.openai.com/v1");
            assert_eq!(
                profile
                    .endpoint_for(&model, Endpoint::CountTokens)
                    .ok()
                    .as_deref(),
                count_path
            );
            assert_eq!(
                profile.endpoints.len(),
                11 + usize::from(count_path.is_some())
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
        assert_eq!(router.endpoints, openai_endpoints());
        assert_eq!(router.endpoints.len(), 4);
        assert_eq!(router.base_url.as_str(), "https://openrouter.ai/api/v1");
        for &(key, path) in EXPECTED_BASE {
            assert_eq!(router.endpoint_for(&model, key)?, path);
        }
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
