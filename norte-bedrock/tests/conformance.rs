//! The [`Model`] contract, run against a real Bedrock adapter.
//!
//! It is the same suite every wire answers ([`model_conformance`]): the
//! reference it reports, the modalities it declares, and the determinism of its
//! continuity. What differs per wire is only how the adapter is built.

use norte_bedrock::{converse::BedrockConverse, presets};
use norte_core::{GenerationCapabilities, Modality};
use norte_http::{
    AuthScheme, AwsCredentials, AwsSigV4, AwsSigningConfig, ServiceBinding, VendorProfile,
};
use norte_testing::model_conformance;

#[test]
fn the_bedrock_adapter_satisfies_the_model_contract() -> Result<(), Box<dyn std::error::Error>> {
    let profile = VendorProfile::builder()
        .preset(presets::converse("us-east-1")?)
        .auth(AuthScheme::AwsSigV4(AwsSigV4::new(
            AwsCredentials::new("AKIDEXAMPLE", "secret"),
            AwsSigningConfig::new("us-east-1", "bedrock"),
        )))
        .build()?;
    let capabilities = GenerationCapabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let adapter = BedrockConverse::new(
        service.bind_model("anthropic.claude-sonnet-4-5-v1:0")?,
        capabilities,
    )?;
    let reference = norte_core::Model::reference(&adapter).clone();
    model_conformance(&adapter, &reference)?;
    Ok(())
}
