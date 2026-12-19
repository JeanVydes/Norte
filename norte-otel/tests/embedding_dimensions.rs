//! The embedding decorator's metric dimensions: the same identity policy as
//! inference, applied to the duration and token instruments.

#[path = "support/metrics.rs"]
mod metrics;
#[path = "support/sdk.rs"]
mod sdk;

use std::sync::Arc;

use norte_core::{
    Embedding, EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse,
    EmbeddingUsage, ModelRef, Part, Result, TextPart,
};
use sdk::TestTelemetry;

/// A model that answers one two-wide vector per input.
struct Scripted(ModelRef);

#[async_trait::async_trait]
impl EmbeddingModel for Scripted {
    fn reference(&self) -> &ModelRef {
        &self.0
    }

    fn capabilities(&self) -> &EmbeddingCapabilities {
        static CAPS: std::sync::OnceLock<EmbeddingCapabilities> = std::sync::OnceLock::new();
        CAPS.get_or_init(EmbeddingCapabilities::default)
    }

    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse> {
        Ok(EmbeddingResponse {
            model: request.model,
            embeddings: vec![Embedding {
                index: 0,
                vector: vec![0.5, 0.25],
            }],
            usage: EmbeddingUsage::default(),
        })
    }
}

fn request() -> Result<EmbeddingRequest> {
    Ok(EmbeddingRequest::new(
        norte_core::ModelRef::new("openai".parse()?, "text-embedding-3-small".parse()?),
        vec![vec![Part::Text(TextPart::new("marker"))]],
    ))
}

fn scripted() -> Result<Arc<dyn EmbeddingModel>> {
    Ok(Arc::new(Scripted(norte_core::ModelRef::new(
        "openai".parse()?,
        "text-embedding-3-small".parse()?,
    ))))
}

fn named<'a>(attributes: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

#[tokio::test]
async fn the_config_is_the_same_policy_as_inference() -> Result<()> {
    let sdk = TestTelemetry::new(
        norte_otel::OtelConfig::new()
            .with_provider_name("openai")
            .with_model_in_metrics(true),
    );
    let decorator = norte_otel::OtelEmbeddingModel::new(scripted()?, sdk.telemetry.clone());
    let _ = decorator.embed(request()?).await?;
    let duration = sdk
        .metrics()
        .into_iter()
        .find(|metric| metric.name == "gen_ai.client.embeddings.duration")
        .expect("duration");
    let attributes = duration.points[0].attributes.clone();
    assert_eq!(named(&attributes, "gen_ai.provider.name"), Some("openai"));
    assert_eq!(
        named(&attributes, "gen_ai.request.model"),
        Some("text-embedding-3-small")
    );
    Ok(())
}

#[tokio::test]
async fn a_host_provider_without_override_is_not_renamed() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let decorator = norte_otel::OtelEmbeddingModel::new(scripted()?, sdk.telemetry.clone());
    let _ = decorator.embed(request()?).await?;
    let duration = sdk
        .metrics()
        .into_iter()
        .find(|metric| metric.name == "gen_ai.client.embeddings.duration")
        .expect("duration");
    let attributes = duration.points[0].attributes.clone();
    assert_eq!(named(&attributes, "norte.provider"), Some("openai"));
    Ok(())
}
