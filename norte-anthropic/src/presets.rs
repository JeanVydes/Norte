//! Known vendors, expressed as named constructors.
//!
//! The preset fixes the Messages wire's vendor data — base `URL`, provider id,
//! the `x-api-key` credential header and the required `anthropic-version` — so
//! the host supplies only its API key, the model id and the capability
//! descriptor. [`AnthropicMessages`](crate::AnthropicMessages) stays available for proxies and
//! self-hosted endpoints.

use norte_core::{ProviderId, Result, WireFamily, operation::InferenceOperation as Op};
use norte_http::{
    AuthRequirement, Endpoint, HeaderName,
    vendor::{PresetRoute, WirePreset},
};

use crate::{WIRE_FILES, WIRE_MESSAGES};

/// Provider id of `Anthropic`.
const ANTHROPIC_PROVIDER: &str = "anthropic";
/// Base `URL` of the `Anthropic` Messages API.
const ANTHROPIC_BASE: &str = "https://api.anthropic.com/v1";
/// The Messages API version this adapter targets.
const ANTHROPIC_VERSION: &str = "2023-06-01";

const MESSAGES: PresetRoute<'static> =
    PresetRoute::new(Endpoint::Inference, "messages", Some(Op::Generation));
const COUNT_TOKENS: PresetRoute<'static> = PresetRoute::new(
    Endpoint::CountTokens,
    "messages/count_tokens",
    Some(Op::CountTokens),
);
const MODELS: PresetRoute<'static> = PresetRoute::new(Endpoint::Models, "models", None);
const BATCH_JOBS: PresetRoute<'static> =
    PresetRoute::new(Endpoint::BatchJobs, "messages/batches", Some(Op::Batch));
const ROUTES: &[PresetRoute<'static>] = &[MESSAGES, COUNT_TOKENS, MODELS];
const BATCH_ROUTES: &[PresetRoute<'static>] = &[MESSAGES, COUNT_TOKENS, MODELS, BATCH_JOBS];
const FILES: &[PresetRoute<'static>] = &[PresetRoute::new(Endpoint::Files, "files", None)];

/// Inspect public routes and authentication for the native service.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn messages() -> Result<WirePreset<'static>> {
    service_preset(WIRE_MESSAGES, ROUTES)
}

/// The native Files resource route and required public authentication header.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn files() -> Result<WirePreset<'static>> {
    service_preset(WIRE_FILES, FILES)
}

/// Native Messages and Batch routes required by the Messages batch adapter.
///
/// # Errors
/// Returns an error if the built-in surface is invalid.
pub fn batch() -> Result<WirePreset<'static>> {
    service_preset(WIRE_MESSAGES, BATCH_ROUTES)
}

fn service_preset(
    wire: &str,
    routes: &'static [PresetRoute<'static>],
) -> Result<WirePreset<'static>> {
    Ok(WirePreset::new(
        ProviderId::new(ANTHROPIC_PROVIDER)?,
        WireFamily::new(wire)?,
        ANTHROPIC_BASE,
        routes,
    )?
    .with_auth_requirement(AuthRequirement::Header {
        name: HeaderName::new("x-api-key")?,
    })
    .with_default_header("anthropic-version", ANTHROPIC_VERSION))
}
