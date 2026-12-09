//! The clock of an operation: it starts before the continuation, and it stops
//! when the operation is finalized.

use std::sync::Arc;
use std::time::Duration;

use norte_core::{Continuation, Layer, Result};

use super::shared::*;

/// What one run of the layer over a continuation reported, read from the
/// exported span and the duration metric.
struct Measured {
    span: Duration,
    first_chunk: Option<Duration>,
    metric: Duration,
}

/// Runs the layer over `next` to the end of its stream, and reads back what a
/// collector would receive.
async fn measured(next: &dyn Continuation) -> Result<Measured> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let layer_context = context();
    let stream = stack.run(&layer_context, request()?, next).await?;
    let _: Vec<_> = stream.collect().await;
    let span = sdk.spans().remove(0);
    let span_duration = span
        .end_time
        .duration_since(span.start_time)
        .unwrap_or_default();
    let first_chunk = attribute(&span, "gen_ai.response.time_to_first_chunk")
        .and_then(|value| value.parse::<f64>().ok())
        .map(Duration::from_secs_f64);
    let duration = metric_points(&sdk, "gen_ai.client.inference.duration");
    let (_, value, _) = duration.first().cloned().unwrap_or_default();
    Ok(Measured {
        span: span_duration,
        first_chunk,
        metric: Duration::from_secs_f64(value),
    })
}

#[tokio::test]
async fn the_opening_latency_is_part_of_the_operation() -> Result<()> {
    let delay = Duration::from_millis(60);
    let measured = measured(&Slow { delay }).await?;
    assert!(
        measured.span >= delay,
        "the span covers the opening: {:?} for a {delay:?} opening",
        measured.span
    );
    assert!(
        measured.metric >= delay,
        "the duration metric covers the opening: {:?}",
        measured.metric
    );
    assert!(
        measured.first_chunk.is_some_and(|first| first >= delay),
        "time to first chunk counts the opening: {:?}",
        measured.first_chunk
    );
    assert!(
        measured.metric <= measured.span,
        "the metric is the span's duration, not a longer one: {:?} vs {:?}",
        measured.metric,
        measured.span
    );
    Ok(())
}

#[tokio::test]
async fn an_immediate_opening_is_a_short_operation() -> Result<()> {
    let measured = measured(&Fixed {
        events: || vec![Ok(finish())],
    })
    .await?;
    assert!(
        measured.span < Duration::from_secs(5),
        "{:?}",
        measured.span
    );
    assert!(
        measured.metric < Duration::from_secs(5),
        "{:?}",
        measured.metric
    );
    Ok(())
}

#[tokio::test]
async fn an_opening_error_keeps_the_time_it_took() -> Result<()> {
    // A failure is not a zero-length operation: the duration is what the
    // opening took, and the outcome and the error class say what happened.
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let layer_context = context();
    let delay = Duration::from_millis(30);
    assert!(
        stack
            .run(&layer_context, request()?, &Failing { delay })
            .await
            .is_err()
    );
    let points = metric_points(&sdk, "gen_ai.client.inference.duration");
    assert_eq!(points.len(), 1, "one measurement for one failed operation");
    let (attributes, value, _) = points.first().cloned().unwrap_or_default();
    assert!(
        Duration::from_secs_f64(value) >= delay,
        "the failed operation's duration is what it took, not zero: {value}"
    );
    let named = |key: &str| {
        attributes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(
        named("norte.outcome"),
        Some("open_failed"),
        "{attributes:?}"
    );
    assert_eq!(named("error.type"), Some("ratelimited"));
    Ok(())
}

#[tokio::test]
async fn a_cancelled_opening_is_recorded_once() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let layer_context = context();
    let opening = stack.run(&layer_context, request()?, &Never);
    let polled = futures_util::poll!(Box::pin(opening));
    assert!(
        matches!(polled, std::task::Poll::Pending),
        "it never answers"
    );
    drop(polled);

    let spans = sdk.spans();
    assert_eq!(spans.len(), 1, "the cancelled span is exported once");
    let points = metric_points(&sdk, "gen_ai.client.inference.duration");
    assert_eq!(points.len(), 1, "and measured once");
    let (attributes, _, _) = points.first().cloned().unwrap_or_default();
    let outcome = attributes
        .iter()
        .find(|(name, _)| name == "norte.outcome")
        .map(|(_, value)| value.as_str());
    assert_eq!(outcome, Some("open_cancelled"), "{attributes:?}");
    assert!(
        !attributes.iter().any(|(name, _)| name == "error.type"),
        "a cancellation is not a provider failure: {attributes:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_dropped_stream_before_its_first_poll_is_abandoned_once() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let continuation = Fixed {
        events: || {
            vec![
                Ok(norte_core::StreamEvent::TextDelta {
                    index: 0,
                    text: "first".to_owned(),
                }),
                Ok(finish()),
            ]
        },
    };
    let layer_context = context();
    let stream = stack.run(&layer_context, request()?, &continuation).await?;
    drop(stream);
    assert_eq!(sdk.spans().len(), 1);
    let points = metric_points(&sdk, "gen_ai.client.inference.duration");
    assert_eq!(points.len(), 1, "finalized exactly once");
    let abandoned = metric_points(&sdk, "norte.stream.abandoned");
    let total: f64 = abandoned.iter().map(|(_, value, _)| value).sum();
    assert_eq!(total, 1.0, "the counter is incremented once: {abandoned:?}");
    Ok(())
}

#[tokio::test]
async fn a_completed_stream_is_not_abandoned() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let _ = run(&sdk, || vec![Ok(finish())]).await;
    assert!(
        metric_points(&sdk, "norte.stream.abandoned").is_empty(),
        "a stream read to the end is not abandoned"
    );
    Ok(())
}
