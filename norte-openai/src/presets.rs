//! The native `OpenAI` vendor, as a named constructor: one per wire.
//!
//! Each function names the wire it speaks, because the two are different
//! surfaces of the same vendor and a caller has to choose:
//!
//! - [`openai_responses`] and [`openai_responses_profile`] for the Responses
//!   API, the primary surface;
//! - [`openai_chat`] and [`openai_chat_profile`] for `Chat Completions`, the
//!   wire most compatible vendors adopted.
//!
//! OpenAI-compatible vendors — `OpenRouter` among them — need no preset: they
//! differ from `OpenAI` only in base `URL` and credentials, which the host
//! already expresses with a [`VendorProfile`] and the generic
//! [`OpenAiChat::new`](crate::OpenAiChat::new) /
//! [`OpenAiResponses::new`](crate::OpenAiResponses::new) constructors.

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

/// The `OpenAI` vendor profile for the Responses wire, bearer authentication.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or base `URL` is invalid.
pub fn openai_responses_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    openai_profile_on(WIRE_RESPONSES, api_key)
}

/// The `OpenAI` vendor profile for the `Chat Completions` wire, bearer
/// authentication.
///
/// # Errors
///
/// Returns an error when the provider id, wire family or base `URL` is invalid.
pub fn openai_chat_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    openai_profile_on(WIRE_CHAT, api_key)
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
    openai_profile_on(WIRE_EMBEDDINGS, api_key)
}

/// An `OpenAI` embedding model over the embeddings wire.
///
/// An `OpenAI` embedding model.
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

fn openai_profile_on(wire: &str, api_key: impl Into<String>) -> Result<VendorProfile> {
    let profile = VendorProfile::new(
        ProviderId::new(OPENAI_PROVIDER)?,
        WireFamily::new(wire)?,
        OPENAI_BASE,
    )?;
    let profile = profile.with_endpoints(openai_endpoints());
    Ok(profile.with_auth(AuthScheme::bearer(api_key)))
}

/// The paths of the `OpenAI` API, which a host can put on a profile of its own.
///
/// Every resource the adapter can reach is declared, whatever wire the profile
/// speaks: the wire is the shape of the body, not the list of places it can be
/// sent. A compatible vendor starts from these and appends what it changes.
#[must_use]
pub fn openai_endpoints() -> Endpoints {
    [
        (Endpoint::Inference, "chat/completions"),
        (Endpoint::Responses, "responses"),
        (Endpoint::Embedding, "embeddings"),
        (Endpoint::Models, "models"),
    ]
    .into_iter()
    .map(|(endpoint, path)| (endpoint, path.to_owned()))
    .collect()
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

    #[test]
    fn each_preset_names_the_endpoint_of_its_own_wire() {
        let responses = openai_responses_profile("sk-test").expect("profile");
        assert_eq!(responses.provider.as_str(), "openai");
        assert_eq!(responses.wire.as_str(), WIRE_RESPONSES);
        assert_eq!(
            responses.endpoint("responses").expect("url").as_str(),
            "https://api.openai.com/v1/responses"
        );

        let chat = openai_chat_profile("sk-test").expect("profile");
        assert_eq!(chat.wire.as_str(), WIRE_CHAT);
        assert_eq!(
            chat.endpoint("chat/completions").expect("url").as_str(),
            "https://api.openai.com/v1/chat/completions"
        );
        let headers = chat.auth.headers().expect("headers");
        assert_eq!(headers[0].1.to_str().expect("value"), "Bearer sk-test");
    }

    #[test]
    fn each_preset_builds_the_adapter_of_its_own_wire() {
        let responses = openai_responses("gpt-5", "sk-test", capabilities()).expect("model");
        assert_eq!(responses.reference().provider.as_str(), "openai");
        assert_eq!(responses.reference().model.as_str(), "gpt-5");

        let chat = openai_chat("gpt-4o", "sk-test", capabilities()).expect("model");
        assert_eq!(chat.reference().model.as_str(), "gpt-4o");
        assert_eq!(
            norte_http::WireAdapter::profile(&chat).wire.as_str(),
            WIRE_CHAT
        );
    }
}
