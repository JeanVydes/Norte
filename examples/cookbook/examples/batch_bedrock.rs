//! Bedrock native batch from a manually signed regional control-plane profile.
//!
//! ```sh
//! AWS_REGION=us-east-1 AWS_ACCESS_KEY_ID=... AWS_SECRET_ACCESS_KEY=... \
//! BEDROCK_MODEL_ID=... BEDROCK_BATCH_ROLE_ARN=... \
//! BEDROCK_INPUT_S3_URI=s3://bucket/input/ BEDROCK_OUTPUT_S3_URI=s3://bucket/output/ \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example batch_bedrock
//! ```
//!
//! Put synthetic Bedrock Converse JSONL input in the S3 location first and
//! grant the configured IAM role access to both prefixes. Norte submits and
//! polls the job, but does not upload or download S3 objects. The output URI
//! remains caller-owned and should follow the bucket's retention policy.

use std::{error::Error, time::Duration};

use norte::batch::{BatchControl, NativeBatch};
use norte::http::{
    AuthScheme, AwsCredentials, AwsSigV4, AwsSigningConfig, Endpoint, ServiceBinding, VendorProfile,
};
use norte::operation::JobPhase;
use norte::{ModelId, ModelRef, ProviderId};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let region = std::env::var("AWS_REGION")?;
    let credentials = AwsCredentials::new(
        std::env::var("AWS_ACCESS_KEY_ID")?,
        std::env::var("AWS_SECRET_ACCESS_KEY")?,
    );
    let credentials = match std::env::var("AWS_SESSION_TOKEN") {
        Ok(token) => credentials.with_session_token(token),
        Err(std::env::VarError::NotPresent) => credentials,
        Err(error) => return Err(error.into()),
    };
    let model = ModelRef::new(
        ProviderId::new("bedrock")?,
        ModelId::new(std::env::var("BEDROCK_MODEL_ID")?)?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire(norte::bedrock::WIRE_BATCH)
        .base_url(format!("https://bedrock.{region}.amazonaws.com"))
        .endpoint(Endpoint::BatchSubmit, "model-invocation-job")
        .endpoint(Endpoint::BatchJobs, "model-invocation-job")
        .endpoint(Endpoint::BatchList, "model-invocation-jobs")
        .auth(AuthScheme::AwsSigV4(AwsSigV4::new(
            credentials,
            AwsSigningConfig::new(&region, "bedrock"),
        )))
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let batch = norte::bedrock::batch::BedrockBatch::try_new(service, None)?;
    let mut job = batch
        .submit(norte::bedrock::batch::BedrockBatchInput {
            model,
            name: "norte-cookbook-synthetic-batch".into(),
            role_arn: std::env::var("BEDROCK_BATCH_ROLE_ARN")?,
            input_s3: std::env::var("BEDROCK_INPUT_S3_URI")?,
            output_s3: std::env::var("BEDROCK_OUTPUT_S3_URI")?,
            invocation: norte::bedrock::batch::Invocation::Converse,
            client_token: std::env::var("BEDROCK_BATCH_CLIENT_TOKEN").ok(),
        })
        .await?;
    println!(
        "submitted Bedrock batch {} phase={:?}",
        job.reference.id(),
        job.phase
    );

    for _ in 0..8 {
        if job.phase.as_ref().and_then(JobPhase::is_terminal) == Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
        job = batch.retrieve(&job.reference).await?;
        println!(
            "batch phase={:?}, counts={:?}, output={:?}",
            job.phase, job.counts, job.storage_output
        );
    }
    println!("job reference: {}", job.reference.id());
    Ok(())
}
