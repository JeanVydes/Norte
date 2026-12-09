//! A cancelled embedding call: a future dropped while it waits is not a call
//! that happened, and the drop must not leave a span open or a metric behind.

#[path = "support/metrics.rs"]
mod metrics;
#[path = "support/sdk.rs"]
mod sdk;

use std::sync::Arc;

use norte_core::{
    EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse, ModelRef, Part,
    Result, TextPart,
};
use sdk::TestTelemetry;

/// A model that never answers.
struct Never(ModelRef);

#[async_trait::async_trait]
impl EmbeddingModel for Never {
    fn reference(&self) -> &ModelRef {
        &self.0
    }

    fn capabilities(&self) -> &EmbeddingCapabilities {
        static CAPS: std::sync::OnceLock<EmbeddingCapabilities> = std::sync::OnceLock::new();
        CAPS.get_or_init(EmbeddingCapabilities::default)
    }

    async fn embed(&self, _: EmbeddingRequest) -> Result<EmbeddingResponse> {
        std::future::pending().await
    }
}

fn request() -> Result<EmbeddingRequest> {
    let model = "openai/text-embedding-3-small".parse()?;
    Ok(EmbeddingRequest::new(
        model,
        vec![vec![Part::Text(TextPart::new("MARKER-ONE"))]],
    ))
}

#[tokio::test]
async fn a_cancelled_embedding_is_not_a_recorded_call() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let model: Arc<dyn EmbeddingModel> = Arc::new(Never("openai/text-embedding-3-small".parse()?));
    let decorator = norte_otel::OtelEmbeddingModel::new(model, sdk.telemetry.clone());
    let call = decorator.embed(request()?);
    let polled = futures_util::poll!(Box::pin(call));
    assert!(matches!(polled, std::task::Poll::Pending));
    drop(polled);
    assert!(
        sdk.metrics()
            .iter()
            .all(|metric| metric.name != "gen_ai.client.embeddings.duration"),
        "a call that never answered is not a measured call"
    );
    Ok(())
}
