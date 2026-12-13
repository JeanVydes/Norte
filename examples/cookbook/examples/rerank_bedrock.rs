//! Native Bedrock Agent Runtime reranking, including SigV4 session credentials.
//!
//! ```sh
//! AWS_REGION=us-east-1 AWS_ACCESS_KEY_ID=... AWS_SECRET_ACCESS_KEY=... \\
//! BEDROCK_RERANK_MODEL_ARN=arn:... cargo run --manifest-path examples/cookbook/Cargo.toml --example rerank_bedrock
//! ```

use std::error::Error;

use norte::http::ported::ranking::HttpReranker;
use norte::http::{
    AuthScheme, AwsCredentials, AwsSigV4, AwsSigningConfig, Endpoint, ServiceBinding, VendorProfile,
};
use norte::rerank::{RankDocument, RankInput, RankLimits, RerankRequest, Reranker};
use norte::{ModelId, ModelRef, ProviderId};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let region = std::env::var("AWS_REGION")?;
    let model = ModelRef::new(
        ProviderId::new("bedrock")?,
        ModelId::new(std::env::var("BEDROCK_RERANK_MODEL_ARN")?)?,
    );
    let mut credentials = AwsCredentials::new(
        std::env::var("AWS_ACCESS_KEY_ID")?,
        std::env::var("AWS_SECRET_ACCESS_KEY")?,
    );
    match std::env::var("AWS_SESSION_TOKEN") {
        Ok(token) => credentials = credentials.with_session_token(token),
        Err(std::env::VarError::NotPresent) => {}
        Err(error) => return Err(error.into()),
    }
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire(norte::bedrock::WIRE_AGENT_RUNTIME_RERANK)
        .base_url(format!(
            "https://bedrock-agent-runtime.{region}.amazonaws.com"
        ))
        .endpoint(Endpoint::Rerank, "rerank")
        .auth(AuthScheme::AwsSigV4(AwsSigV4::new(
            credentials,
            AwsSigningConfig::new(region, "bedrock"),
        )))
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    let reranker = HttpReranker::new(
        service.bind_reference(model)?,
        norte::bedrock::rerank::AgentRanking,
        RankLimits::builder()
            .documents(1_000)
            .input_bytes(1024 * 1024)
            .build()?,
    )?;
    let request = RerankRequest::new(
        RankInput::text("Which page explains SigV4?"),
        vec![
            RankDocument::new(RankInput::text("SigV4 signs the finalized HTTP request."))
                .with_id("signing"),
            RankDocument::new(RankInput::text("Realtime streams use a duplex socket."))
                .with_id("realtime"),
        ],
    )
    .with_top_k(2)?;

    let answer = reranker.rerank(request).await?;
    for row in &answer.results {
        println!(
            "index={} id={:?} native_score={}",
            row.index, row.id, row.score
        );
    }
    println!("usage reported: {}", answer.usage.is_some());
    Ok(())
}
