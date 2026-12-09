//! Known vendors, expressed as named constructors.
//!
//! The preset fixes the Messages wire's vendor data — base `URL`, provider id,
//! the `x-api-key` credential header and the required `anthropic-version` — so
//! the host supplies only its API key, the model id and the capability
//! descriptor. [`AnthropicMessages`] stays available for proxies and
//! self-hosted endpoints.

use norte_core::operation::InferenceOperation as Op;
use norte_core::{Capabilities, ModelRef, ProviderId, Result, WireFamily};
use norte_http::vendor::{PresetAuth, PresetRoute as R, WirePreset};
use norte_http::{AuthScheme, Endpoint, Endpoints, VendorProfile, WireAdapter};

use crate::WIRE_MESSAGES;
use crate::messages::AnthropicMessages;

/// Provider id of `Anthropic`.
const ANTHROPIC_PROVIDER: &str = "anthropic";
/// Base `URL` of the `Anthropic` Messages API.
const ANTHROPIC_BASE: &str = "https://api.anthropic.com/v1";
/// The Messages API version this adapter targets.
const ANTHROPIC_VERSION: &str = "2023-06-01";

const GENERATION: &[R<'static>] = &[
    R::new(Endpoint::Inference, "messages", Some(Op::Generation)),
    R::new(
        Endpoint::CountTokens,
        "messages/count_tokens",
        Some(Op::CountTokens),
    ),
    R::new(Endpoint::Models, "models", None),
];
const BATCH: &[R<'static>] = &[R::new(
    Endpoint::BatchJobs,
    "messages/batches",
    Some(Op::Batch),
)];
fn surface(wire: &str, routes: &'static [R<'static>]) -> Result<WirePreset<'static>> {
    WirePreset::new(
        ProviderId::new(ANTHROPIC_PROVIDER)?,
        WireFamily::new(wire)?,
        ANTHROPIC_BASE,
        routes,
    )?
    .with_authentication([PresetAuth::Header("x-api-key")])?
    .with_public_header("anthropic-version", ANTHROPIC_VERSION)
}
/// Credential-free generation surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn anthropic_preset() -> Result<WirePreset<'static>> {
    surface(WIRE_MESSAGES, GENERATION)
}
/// Credential-free batch surface.
/// # Errors
/// Rejects an invalid built-in transport configuration.
pub fn anthropic_batch_preset() -> Result<WirePreset<'static>> {
    surface("anthropic.batch", BATCH)
}
/// Bind the generation surface using a host-provided key.
/// # Errors
/// Rejects invalid profile data or a malformed credential header.
pub fn anthropic_profile(api_key: impl Into<String>) -> Result<VendorProfile> {
    anthropic_preset()?.profile(AuthScheme::header("x-api-key", api_key))
}
/// Combined route dictionary for hosts composing custom profiles, not model capabilities.
#[must_use]
pub fn anthropic_endpoints() -> Endpoints {
    [GENERATION, BATCH]
        .into_iter()
        .flatten()
        .map(|r| (r.endpoint, r.path.to_owned()))
        .collect()
}
/// An `Anthropic` model over the Messages wire.
///
/// # Errors
///
/// Returns an error when the model id is invalid or the default `HTTP` client
/// cannot be built.
pub fn anthropic(
    model: &str,
    api_key: impl Into<String>,
    capabilities: Capabilities,
) -> Result<AnthropicMessages> {
    let profile = anthropic_profile(api_key)?;
    let reference = ModelRef::new(profile.provider.clone(), model.parse()?);
    <AnthropicMessages as WireAdapter>::new(reference, profile, capabilities)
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
    fn anthropic_targets_the_messages_endpoint_with_required_headers() {
        let profile = anthropic_profile("sk-ant-test").expect("profile");
        assert_eq!(profile.provider.as_str(), "anthropic");
        assert_eq!(profile.wire.as_str(), WIRE_MESSAGES);
        assert_eq!(
            profile.endpoint("messages").expect("url").as_str(),
            "https://api.anthropic.com/v1/messages"
        );
        let headers = profile.auth.headers().expect("headers");
        assert_eq!(headers[0].0.as_str(), "x-api-key");
        assert_eq!(
            profile.headers.get("anthropic-version").map(String::as_str),
            Some(ANTHROPIC_VERSION)
        );
    }

    #[test]
    fn anthropic_builds_a_model_from_host_inputs() {
        let model = anthropic("claude-sonnet-4-5", "sk-ant-test", capabilities()).expect("model");
        assert_eq!(model.reference().provider.as_str(), "anthropic");
        assert_eq!(model.reference().model.as_str(), "claude-sonnet-4-5");
    }
}
