//! A cancelled embedding call: a future dropped while it waits still happened
//! (it took time and started a request), so it is measured once as cancelled,
//! without usage, dimensions or a provider failure it did not have.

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
    let model = norte_core::ModelRef::new("openai".parse()?, "text-embedding-3-small".parse()?);
    Ok(EmbeddingRequest::new(
        model,
        vec![vec![Part::Text(TextPart::new("MARKER-ONE"))]],
    ))
}

#[tokio::test]
async fn a_cancelled_embedding_is_measured_once_as_cancelled() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let model: Arc<dyn EmbeddingModel> = Arc::new(Never(norte_core::ModelRef::new(
        "openai".parse()?,
        "text-embedding-3-small".parse()?,
    )));
    let decorator = norte_otel::OtelEmbeddingModel::new(model, sdk.telemetry.clone());
    let call = decorator.embed(request()?);
    let polled = futures_util::poll!(Box::pin(call));
    assert!(matches!(polled, std::task::Poll::Pending));
    drop(polled);

    let duration = sdk
        .metrics()
        .into_iter()
        .find(|metric| metric.name == "gen_ai.client.embeddings.duration")
        .expect("a cancelled call took time, so it is measured");
    assert_eq!(duration.points.len(), 1, "exactly once");
    let attributes = &duration.points[0].attributes;
    let named = |key: &str| {
        attributes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(named("norte.outcome"), Some("open_cancelled"));
    assert_eq!(
        named("error.type"),
        None,
        "a cancellation is not a provider failure"
    );
    assert_eq!(named("norte.provider"), Some("openai"));
    // No usage or width is invented for a call that never answered.
    assert!(
        sdk.metrics()
            .iter()
            .all(|metric| metric.name != "gen_ai.client.embeddings.operation.input_tokens")
    );
    // The span says the same thing as the metric: the operation was
    // cancelled, not completed and not failed by the provider.
    let span = &sdk.spans()[0];
    let attribute = |key: &str| {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    };
    assert_eq!(
        attribute("norte.outcome").as_deref(),
        Some("open_cancelled")
    );
    assert_eq!(attribute("error.type"), None);
    assert_eq!(
        attribute("norte.embeddings.returned_dimensions"),
        None,
        "no vector came back"
    );
    Ok(())
}
