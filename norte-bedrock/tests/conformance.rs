//! The [`Model`] contract, run against a real Bedrock adapter.
//!
//! It is the same suite every wire answers ([`model_conformance`]): the
//! reference it reports, the modalities it declares, and the determinism of its
//! continuity. What differs per wire is only how the adapter is built.

use norte_bedrock::presets::{bedrock_converse, bedrock_converse_profile};
use norte_core::{Capabilities, Modality};
use norte_testing::model_conformance;

#[test]
fn the_bedrock_adapter_satisfies_the_model_contract() -> Result<(), Box<dyn std::error::Error>> {
    let profile = bedrock_converse_profile(
        "us-east-1",
        norte_http::AwsCredentials::new("AKIDEXAMPLE", "secret"),
    )?;
    let capabilities = Capabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build();
    let adapter = bedrock_converse("anthropic.claude-sonnet-4-5-v1:0", &profile, capabilities)?;
    let reference = norte_core::Model::reference(&adapter).clone();
    model_conformance(&adapter, &reference)?;
    Ok(())
}
