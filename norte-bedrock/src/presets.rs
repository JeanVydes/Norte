//! The `Amazon Bedrock` vendor, as a named constructor.
//!
//! Bedrock serves many models behind one wire, so there is nothing per model
//! here: a preset fixes the region's endpoint and an authentication, and the
//! host chooses the model with a [`norte_core::ModelRef`] and declares what it can do with
//! [`norte_core::Capabilities`]. Two authentications are presets of their own, because a
//! Bedrock API key and AWS credentials are different values, not a flag.

use norte_core::{Capabilities, ModelRef, ProviderId, Result, WireFamily};
use norte_http::{
    AuthScheme, AwsCredentials, AwsSigV4, AwsSigningConfig, Endpoint, Endpoints, VendorProfile,
    WireAdapter,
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
    if region.is_empty()
        || !region
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(norte_core::Error::InvalidInput(
            "invalid Bedrock control-plane region".into(),
        ));
    }
    Ok(VendorProfile::new(
        ProviderId::new(BEDROCK_PROVIDER)?,
        WireFamily::new("bedrock-batch")?,
        &format!("https://bedrock.{region}.amazonaws.com"),
    )?
    .with_endpoint(Endpoint::BatchSubmit, "model-invocation-job")
    .with_endpoint(Endpoint::BatchJobs, "model-invocation-job")
    .with_endpoint(Endpoint::BatchList, "model-invocation-jobs")
    .with_auth(auth))
}
/// The profile of `Converse` for `region`, authenticated with `auth`.
///
/// # Errors
///
/// Returns an error when the provider id, the wire family or the base `URL` is
/// invalid.
pub fn bedrock_converse_profile_with(region: &str, auth: AuthScheme) -> Result<VendorProfile> {
    let profile = VendorProfile::new(
        ProviderId::new(BEDROCK_PROVIDER)?,
        WireFamily::new(WIRE_CONVERSE)?,
        &bedrock_base_url(region),
    )?;
    Ok(profile.with_endpoints(bedrock_endpoints()).with_auth(auth))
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
    [
        (Endpoint::Inference, CONVERSE_STREAM),
        (Endpoint::InferenceBlocking, CONVERSE),
        (Endpoint::CountTokens, "model/{model}/count-tokens"),
    ]
    .into_iter()
    .map(|(endpoint, path)| (endpoint, path.to_owned()))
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
