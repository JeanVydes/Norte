//! The harness the layer cases share: a real layer, scripted continuations and
//! the helpers that read the exported telemetry back.

use std::sync::Arc;

use norte_core::{
    Continuation, CorrelationId, Layer, LayerContext, Message, ModelRequest, ModelStream, Result,
    StreamEvent, Usage,
};

// The names a case file uses without importing them itself: the harness brings
// the SDK handle, the stream and the core types it asserts on.
pub(super) use crate::support::sdk::TestTelemetry;
pub(super) use futures_util::StreamExt as _;

/// A continuation that answers with `events`, as the model below the stack
/// would.
///
/// The events are a factory, not a value: a `StreamEvent` is not `Clone` (it
/// may hold opaque continuity bytes), so each call builds its own.
pub(super) struct Fixed {
    pub(super) events: fn() -> Vec<std::result::Result<StreamEvent, norte_core::Error>>,
}

#[async_trait::async_trait]
impl Continuation for Fixed {
    async fn call(&self, _context: &LayerContext, _request: ModelRequest) -> Result<ModelStream> {
        Ok(Box::pin(futures_util::stream::iter((self.events)())))
    }
}

/// A continuation that fails after waiting, as a provider that rejects a
/// request once it has taken the time to look at it.
pub(super) struct Failing {
    pub(super) delay: std::time::Duration,
}

#[async_trait::async_trait]
impl Continuation for Failing {
    async fn call(&self, _context: &LayerContext, _request: ModelRequest) -> Result<ModelStream> {
        tokio::time::sleep(self.delay).await;
        Err(norte_core::Error::provider(norte_core::ProviderError::new(
            norte_core::ProviderErrorKind::RateLimited,
            "slow",
        )))
    }
}

/// A continuation that waits before answering, as a provider that spends time
/// opening the stream does.
pub(super) struct Slow {
    pub(super) delay: std::time::Duration,
}

#[async_trait::async_trait]
impl Continuation for Slow {
    async fn call(&self, _context: &LayerContext, _request: ModelRequest) -> Result<ModelStream> {
        tokio::time::sleep(self.delay).await;
        // One chunk after the delay: the first content, not just the finish.
        Ok(Box::pin(futures_util::stream::iter(vec![
            Ok(StreamEvent::TextDelta {
                index: 0,
                text: "late".to_owned(),
            }),
            Ok(finish()),
        ])))
    }
}

/// A continuation that never answers, so a test can drop the opening future.
pub(super) struct Never;

#[async_trait::async_trait]
impl Continuation for Never {
    async fn call(&self, _context: &LayerContext, _request: ModelRequest) -> Result<ModelStream> {
        std::future::pending().await
    }
}

pub(super) fn request() -> Result<ModelRequest> {
    let model = norte_core::ModelRef::new("openai".parse()?, "gpt-5".parse()?);
    let mut request = ModelRequest::new(model, vec![Message::user("hello")]);
    request.params.max_output_tokens = Some(256);
    request.params.temperature = Some(0.2);
    Ok(request)
}

pub(super) fn context() -> LayerContext {
    LayerContext {
        correlation: CorrelationId::new(),
        turn: 3,
    }
}

/// Runs the stack of one layer around `events`, reading every event to the end.
pub(super) async fn run(
    sdk: &TestTelemetry,
    events: fn() -> Vec<std::result::Result<StreamEvent, norte_core::Error>>,
) -> Result<Vec<std::result::Result<StreamEvent, norte_core::Error>>> {
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let continuation = Fixed { events };
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let stream = stack.run(&context(), request()?, &continuation).await?;
    Ok(stream.collect().await)
}

pub(super) fn finish() -> StreamEvent {
    StreamEvent::Finish(norte_core::FinishReason::Stop)
}

/// One usage snapshot; `Usage` is non-exhaustive outside its crate, so it is
/// built field by field.
pub(super) fn usage(input: u64, output: u64) -> Usage {
    let mut usage = Usage::default();
    usage.input_tokens = Some(input);
    usage.output_tokens = Some(output);
    usage
}

/// The value of one span attribute, rendered, or `None`.
pub(super) fn attribute(span: &opentelemetry_sdk::trace::SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| kv.value.to_string())
}

/// One exported metric point: its attributes, its value and how many
/// measurements it aggregated.
pub(super) type Point = (Vec<(String, String)>, f64, u64);

/// Every exported value of one metric, by attribute set.
pub(super) fn metric_points(sdk: &TestTelemetry, name: &str) -> Vec<Point> {
    sdk.metrics()
        .iter()
        .filter(|metric| metric.name == name)
        .flat_map(|metric| metric.points.iter())
        .map(|point| (point.attributes.clone(), point.value, point.count))
        .collect()
}
