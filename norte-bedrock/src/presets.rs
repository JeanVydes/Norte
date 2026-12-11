//! The `Amazon Bedrock` vendor, as a named constructor.
//!
//! Bedrock serves many models behind one wire, so there is nothing per model
//! here: a preset fixes the region's endpoint and an authentication, and the
//! host chooses the model with a [`norte_core::ModelRef`] and declares what it can do with
//! [`norte_core::Capabilities`]. Two authentications are presets of their own, because a
//! Bedrock API key and AWS credentials are different values, not a flag.

use norte_core::{
    Capabilities, ModelRef, ProviderId, Result, WireFamily, operation::InferenceOperation as Op,
};
use norte_http::{
    AuthRequirement, AuthScheme, AwsCredentials, AwsSigV4, AwsSigningConfig, Endpoint, Endpoints,
    VendorProfile, WireAdapter,
    vendor::{PresetResource, PresetRoute, WirePreset},
};

use crate::WIRE_CONVERSE;
use crate::converse::BedrockConverse;

/// Provider id of `Amazon Bedrock`.
const BEDROCK_PROVIDER: &str = "bedrock";

/// The signing service of the Bedrock runtime, which is `bedrock` and not
/// `bedrock-runtime`.
const SIGNING_SERVICE: &str = "bedrock";

/// The region the profile is built for, and the host's own when it names none.
pub const DEFAULT_REGION: &str = "us-east-1";

/// The path of `ConverseSession` inference, relative to the region's endpoint.
const CONVERSE_STREAM: &str = "model/{model}/converse-stream";

/// The path of the blocking `Converse` call.
const CONVERSE: &str = "model/{model}/converse";

const RUNTIME: &[PresetRoute<'static>] = &[
    PresetRoute::new(Endpoint::Inference, CONVERSE_STREAM, Some(Op::Generation)),
    PresetRoute::new(Endpoint::InferenceBlocking, CONVERSE, Some(Op::Generation)),
    PresetRoute::new(
        Endpoint::CountTokens,
        "model/{model}/count-tokens",
        Some(Op::CountTokens),
    ),
];
const INVOCATIONS: &str = "model-invocation-job";
const CONTROL: &[PresetRoute<'static>] = &[
    PresetRoute::new(Endpoint::BatchSubmit, INVOCATIONS, Some(Op::Batch))
        .with_resources(&[PresetResource::ObjectStorage]),
    PresetRoute::new(Endpoint::BatchJobs, INVOCATIONS, Some(Op::Batch)),
    PresetRoute::new(
        Endpoint::BatchList,
        "model-invocation-jobs",
        Some(Op::Batch),
    ),
];

/// The region's endpoint.
#[must_use]
pub fn bedrock_base_url(region: &str) -> String {
    format!("https://bedrock-runtime.{region}.amazonaws.com")
}

/// Control-plane profile for native batch jobs, separate from the runtime host.
///
/// # Errors
/// Rejects invalid region labels and origins.
pub fn bedrock_batch_profile_with(region: &str, auth: AuthScheme) -> Result<VendorProfile> {
    Ok(control(region)?.profile(auth))
}

fn regional(
    region: &str,
    family: &str,
    base: &str,
    routes: &'static [PresetRoute<'static>],
) -> Result<WirePreset<'static>> {
    if region.is_empty()
        || !region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(norte_core::Error::InvalidInput(
            "invalid Bedrock region label".into(),
        ));
    }
    WirePreset::new(
        ProviderId::new(BEDROCK_PROVIDER)?,
        WireFamily::new(family)?,
        base,
        routes,
    )
}

fn signing(region: &str) -> AuthRequirement {
    AuthRequirement::AwsSigV4 {
        service: SIGNING_SERVICE.into(),
        region: region.into(),
    }
}

fn runtime(region: &str) -> Result<WirePreset<'static>> {
    Ok(
        regional(region, WIRE_CONVERSE, &bedrock_base_url(region), RUNTIME)?
            .with_auth_requirement(signing(region))
            .with_auth_requirement(AuthRequirement::Bearer),
    )
}

fn control(region: &str) -> Result<WirePreset<'static>> {
    Ok(regional(
        region,
        "bedrock-batch",
        &format!("https://bedrock.{region}.amazonaws.com"),
        CONTROL,
    )?
    .with_auth_requirement(signing(region))
    .with_auth_requirement(AuthRequirement::Bearer))
}

/// The regional Agent Runtime reranking surface.
///
/// # Errors
/// Returns an error for an invalid region label or origin.
pub fn bedrock_rerank_preset(region: &str) -> Result<WirePreset<'static>> {
    const RERANK: &[PresetRoute<'static>] = &[PresetRoute::new(
        Endpoint::Rerank,
        "rerank",
        Some(Op::Rerank),
    )];
    Ok(regional(
        region,
        "bedrock.rerank",
        &format!("https://bedrock-agent-runtime.{region}.amazonaws.com"),
        RERANK,
    )?
    .with_auth_requirement(signing(region)))
}

/// Inspect the regional runtime and control-plane surfaces without loading credentials.
/// Each surface binds its own authentication on demand; neither is a model capability.
///
/// # Errors
/// Rejects invalid region labels or service origins.
pub fn bedrock_presets(region: &str) -> Result<[WirePreset<'static>; 2]> {
    Ok([runtime(region)?, control(region)?])
}

/// The profile of `Converse` for `region`, authenticated with `auth`.
///
/// # Errors
///
/// Returns an error when the provider id, the wire family or the base `URL` is
/// invalid.
pub fn bedrock_converse_profile_with(region: &str, auth: AuthScheme) -> Result<VendorProfile> {
    Ok(runtime(region)?.profile(auth))
}

/// The profile of `Converse` for `region`, signed with AWS credentials.
///
/// # Errors
///
/// Returns an error when the provider id, the wire family or the base `URL` is
/// invalid.
pub fn bedrock_converse_profile(
    region: &str,
    credentials: AwsCredentials,
) -> Result<VendorProfile> {
    bedrock_converse_profile_with(
        region,
        AuthScheme::AwsSigV4(AwsSigV4::new(
            credentials,
            AwsSigningConfig::new(region, SIGNING_SERVICE),
        )),
    )
}

/// The profile of `Converse` for `region`, authenticated with a Bedrock API
/// key.
///
/// # Errors
///
/// Returns an error when the provider id, the wire family or the base `URL` is
/// invalid.
pub fn bedrock_converse_profile_with_api_key(
    region: &str,
    api_key: impl Into<String>,
) -> Result<VendorProfile> {
    bedrock_converse_profile_with(region, AuthScheme::bearer(api_key))
}

/// A `ConverseStream` model for `model`, under `profile`.
///
/// # Errors
///
/// Returns an error when the model id is invalid, when the profile declares a
/// quirk this wire cannot apply, or when the default `HTTP` client cannot be
/// built.
pub fn bedrock_converse(
    model: &str,
    profile: &VendorProfile,
    capabilities: Capabilities,
) -> Result<BedrockConverse> {
    let reference = ModelRef::new(profile.provider.clone(), model.parse()?);
    <BedrockConverse as WireAdapter>::new(reference, profile.clone(), capabilities)
}

/// The paths of the Bedrock runtime, which a host can put on a profile of its
/// own.
#[must_use]
pub fn bedrock_endpoints() -> Endpoints {
    RUNTIME
        .iter()
        .map(|r| (r.endpoint, r.path.to_owned()))
        .collect()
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
    fn the_endpoint_is_the_regions_and_the_model_is_in_the_path() {
        let profile =
            bedrock_converse_profile("eu-west-1", AwsCredentials::new("AKIDEXAMPLE", "secret"))
                .expect("profile");
        assert_eq!(profile.provider.as_str(), "bedrock");
        assert_eq!(profile.wire.as_str(), WIRE_CONVERSE);
        assert_eq!(
            profile
                .endpoint(
                    &bedrock_endpoints()
                        .get(&Endpoint::Inference)
                        .map(|path| path.replace("{model}", "anthropic.claude"))
                        .unwrap_or_default()
                )
                .expect("url")
                .as_str(),
            "https://bedrock-runtime.eu-west-1.amazonaws.com/model/anthropic.claude/converse-stream"
        );
    }

    #[test]
    fn the_preset_builds_the_adapter() {
        let profile =
            bedrock_converse_profile_with_api_key("us-east-1", "bedrock-key").expect("profile");
        let adapter =
            bedrock_converse("amazon.nova-pro-v1:0", &profile, capabilities()).expect("model");
        assert_eq!(adapter.reference().model.as_str(), "amazon.nova-pro-v1:0");
        assert!(profile.sigv4().is_none(), "an API key is not a signer");
        let signed =
            bedrock_converse_profile("us-east-1", AwsCredentials::new("AKIDEXAMPLE", "secret"))
                .expect("profile");
        assert!(signed.sigv4().is_some());
    }
}
