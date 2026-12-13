//! Amazon Bedrock ConverseStream with host-resolved AWS credentials.
//!
//! Set `AWS_REGION`, `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, and
//! `BEDROCK_MODEL` (a Bedrock model ID or inference profile ARN). Set
//! `AWS_SESSION_TOKEN` when using temporary credentials.
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example bedrock_converse
//! ```

use std::{env, error::Error};

use norte::bedrock::{BedrockConverse, WIRE_CONVERSE};
use norte::http::{
    AuthScheme, AwsCredentials, AwsSigV4, AwsSigningConfig, Endpoint, ServiceBinding, VendorProfile,
};
use norte::{GenerationCapabilities, Modality, StreamingGranularity};

#[path = "support/model.rs"]
mod support;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let region = env::var("AWS_REGION")?;
    let mut credentials = AwsCredentials::new(
        env::var("AWS_ACCESS_KEY_ID")?,
        env::var("AWS_SECRET_ACCESS_KEY")?,
    );
    if let Ok(token) = env::var("AWS_SESSION_TOKEN") {
        if !token.is_empty() {
            credentials = credentials.with_session_token(token);
        }
    }
    let profile = VendorProfile::builder()
        .provider("bedrock")
        .wire(WIRE_CONVERSE)
        .base_url(format!("https://bedrock-runtime.{region}.amazonaws.com"))
        .endpoint(Endpoint::Inference, "model/{model}/converse-stream")
        .auth(AuthScheme::AwsSigV4(AwsSigV4::new(
            credentials,
            AwsSigningConfig::new(&region, "bedrock"),
        )))
        .build()?;
    let model_id = env::var("BEDROCK_MODEL")?;
    let model = BedrockConverse::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(model_id)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .streaming(StreamingGranularity::Delta)
            .build()?,
    )?;

    let _assembled = support::run(&model, "Explain a prompt cache in one sentence.").await?;
    Ok(())
}
