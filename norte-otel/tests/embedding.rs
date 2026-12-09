//! The embedding decorator: the span it exports, the response it hands back
//! unchanged, the error it does not hide, and the configuration it honours.

// The SDK, and the metric reader its instruments are checked with: the
// decorator records both a span and metrics, so the case reads both.
#[path = "support/metrics.rs"]
mod metrics;
#[path = "support/sdk.rs"]
mod sdk;

use std::sync::Arc;

use norte_core::{
    Embedding, EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse,
    EmbeddingUsage, ModelRef, Part, Result, TextPart,
};
use opentelemetry::trace::SpanKind;

use sdk::TestTelemetry;

/// An embedding model that answers with one vector per input, or fails, after
/// an optional wait.
struct Scripted {
    reference: ModelRef,
    fail: bool,
    widths: Vec<usize>,
}

#[async_trait::async_trait]
impl EmbeddingModel for Scripted {
    fn reference(&self) -> &ModelRef {
        &self.reference
    }

    fn capabilities(&self) -> &EmbeddingCapabilities {
        static CAPS: std::sync::OnceLock<EmbeddingCapabilities> = std::sync::OnceLock::new();
        CAPS.get_or_init(EmbeddingCapabilities::default)
    }

    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse> {
        if self.fail {
            return Err(norte_core::Error::provider(norte_core::ProviderError::new(
                norte_core::ProviderErrorKind::RateLimited,
                "slow down",
            )));
        }
        let embeddings = request
            .inputs
            .iter()
            .enumerate()
            .map(|(index, _)| Embedding {
                index: u32::try_from(index).unwrap_or(0),
                vector: vec![0.5; self.widths.get(index).copied().unwrap_or(0)],
            })
            .collect();
        let mut usage = EmbeddingUsage::default();
        usage.input_tokens = Some(7);
        Ok(EmbeddingResponse {
            model: request.model,
            embeddings,
            usage,
        })
    }
}

fn scripted(fail: bool) -> Result<Arc<dyn EmbeddingModel>> {
    Ok(Arc::new(Scripted {
        reference: "openai/text-embedding-3-small".parse()?,
        fail,
        widths: vec![2, 2],
    }))
}

fn request() -> Result<EmbeddingRequest> {
    let model = "openai/text-embedding-3-small".parse()?;
    Ok(EmbeddingRequest::new(
        model,
        vec![
            vec![Part::Text(TextPart::new("MARKER-ONE"))],
            vec![Part::Text(TextPart::new("MARKER-TWO"))],
        ],
    ))
}

fn named<'a>(attributes: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

#[tokio::test]
async fn a_call_exports_one_span_with_counts_and_no_content() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let decorator = norte_otel::OtelEmbeddingModel::new(scripted(false)?, sdk.telemetry.clone());
    let response = decorator.embed(request()?).await?;
    assert_eq!(response.embeddings.len(), 2, "the response is unchanged");

    let spans = sdk.spans();
    assert_eq!(spans.len(), 1);
    let span = &spans[0];
    assert_eq!(span.name, "gen_ai.client.embeddings");
    assert_eq!(span.span_kind, SpanKind::Client);
    let attribute = |key: &str| {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    };
    assert_eq!(
        attribute("gen_ai.operation.name").as_deref(),
        Some("embeddings")
    );
    assert_eq!(
        attribute("gen_ai.request.model").as_deref(),
        Some("text-embedding-3-small")
    );
    assert_eq!(
        attribute("norte.embeddings.input_count").as_deref(),
        Some("2")
    );
    assert_eq!(
        attribute("norte.embeddings.returned_dimensions").as_deref(),
        Some("2")
    );
    assert_eq!(attribute("gen_ai.usage.input_tokens").as_deref(), Some("7"));
    // No input and no vector reaches the span.
    let rendered: Vec<String> = span
        .attributes
        .iter()
        .map(|kv| kv.value.to_string())
        .collect();
    assert!(
        !rendered
            .iter()
            .any(|value| value.contains("MARKER") || value.contains("0.5")),
        "{rendered:?}"
    );

    let collected = sdk.metrics();
    let duration = collected
        .iter()
        .find(|metric| metric.name == "gen_ai.client.embeddings.duration")
        .expect("the embeddings duration");
    assert_eq!(duration.unit, "s");
    assert_eq!(duration.points.len(), 1, "one measurement per call");
    let tokens = collected
        .iter()
        .find(|metric| metric.name == "gen_ai.client.embeddings.operation.input_tokens")
        .expect("the embedding token count");
    assert_eq!(tokens.points[0].value, 7.0);
    Ok(())
}

#[tokio::test]
async fn a_failure_is_an_error_span_and_the_same_error() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let decorator = norte_otel::OtelEmbeddingModel::new(scripted(true)?, sdk.telemetry.clone());
    let Err(error) = decorator.embed(request()?).await else {
        panic!("the inner model fails")
    };
    assert!(error.to_string().contains("slow down"), "{error}");
    let spans = sdk.spans();
    assert_eq!(spans.len(), 1);
    assert!(
        matches!(spans[0].status, opentelemetry::trace::Status::Error { .. }),
        "{:?}",
        spans[0].status
    );
    Ok(())
}

#[tokio::test]
async fn the_requested_dimensions_are_on_the_span_even_when_the_call_fails() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let decorator = norte_otel::OtelEmbeddingModel::new(scripted(true)?, sdk.telemetry.clone());
    let mut request = request()?;
    request.dimensions = Some(256);
    assert!(decorator.embed(request).await.is_err());
    let span = &sdk.spans()[0];
    let dimensions = span
        .attributes
        .iter()
        .find(|kv| kv.key.as_str() == "gen_ai.embeddings.dimension.count")
        .map(|kv| kv.value.to_string());
    assert_eq!(
        dimensions.as_deref(),
        Some("256"),
        "a known parameter is recorded before the call, not only on success"
    );
    Ok(())
}

#[tokio::test]
async fn no_vectors_means_no_returned_dimensions() -> Result<()> {
    struct Empty(ModelRef);
    #[async_trait::async_trait]
    impl EmbeddingModel for Empty {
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
                embeddings: Vec::new(),
                usage: EmbeddingUsage::default(),
            })
        }
    }
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let model: Arc<dyn EmbeddingModel> = Arc::new(Empty("openai/text-embedding-3-small".parse()?));
    let decorator = norte_otel::OtelEmbeddingModel::new(model, sdk.telemetry.clone());
    let _ = decorator.embed(request()?).await?;
    assert!(
        !sdk.spans()[0]
            .attributes
            .iter()
            .any(|kv| kv.key.as_str() == "norte.embeddings.returned_dimensions"),
        "no vector is not a zero width"
    );
    Ok(())
}

#[tokio::test]
async fn mixed_widths_report_no_dimensions() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let model: Arc<dyn EmbeddingModel> = Arc::new(Scripted {
        reference: "openai/text-embedding-3-small".parse()?,
        fail: false,
        widths: vec![2, 3],
    });
    let decorator = norte_otel::OtelEmbeddingModel::new(model, sdk.telemetry.clone());
    let _ = decorator.embed(request()?).await?;
    assert!(
        !sdk.spans()[0]
            .attributes
            .iter()
            .any(|kv| kv.key.as_str() == "norte.embeddings.returned_dimensions"),
        "the first vector's width would describe only one input"
    );
    Ok(())
}

#[tokio::test]
async fn the_config_is_the_same_policy_as_inference() -> Result<()> {
    let sdk = TestTelemetry::new(
        norte_otel::OtelConfig::new()
            .with_provider_name("openai")
            .with_model_in_metrics(true),
    );
    let decorator = norte_otel::OtelEmbeddingModel::new(scripted(false)?, sdk.telemetry.clone());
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
    let decorator = norte_otel::OtelEmbeddingModel::new(scripted(false)?, sdk.telemetry.clone());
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

#[tokio::test]
async fn the_port_methods_are_the_inner_ones() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = scripted(false)?;
    let decorator = norte_otel::OtelEmbeddingModel::new(inner.clone(), sdk.telemetry.clone());
    assert_eq!(decorator.reference(), inner.reference());
    assert_eq!(decorator.capabilities(), inner.capabilities());
    Ok(())
}
