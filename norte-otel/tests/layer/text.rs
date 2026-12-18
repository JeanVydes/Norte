//! Text, usage and the first chunk: what a request and its events put on the span.

use std::sync::Arc;

use norte_core::{Error, Layer, Message, ModelRequest, StreamEvent};
use opentelemetry::trace::SpanKind;

use super::shared::*;
use norte_core::Result;

#[tokio::test]
async fn the_span_has_the_conventions_attributes() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new().with_provider_name("openai"));
    let _ = run(&sdk, || vec![Ok(finish())]).await?;
    let spans = sdk.spans();
    assert_eq!(spans.len(), 1);
    let span = &spans[0];
    assert_eq!(span.name, "chat gpt-5");
    assert_eq!(span.span_kind, SpanKind::Client);
    let attribute = |key: &str| {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    };
    assert_eq!(attribute("gen_ai.operation.name").as_deref(), Some("chat"));
    assert_eq!(attribute("gen_ai.provider.name").as_deref(), Some("openai"));
    assert_eq!(attribute("gen_ai.request.model").as_deref(), Some("gpt-5"));
    assert_eq!(
        attribute("gen_ai.request.max_tokens").as_deref(),
        Some("256")
    );
    assert_eq!(attribute("gen_ai.request.stream").as_deref(), Some("true"));
    // A string array, as the convention types it, not a joined string.
    let reasons = span
        .attributes
        .iter()
        .find(|kv| kv.key.as_str() == "gen_ai.response.finish_reasons")
        .map(|kv| kv.value.clone());
    assert_eq!(
        reasons,
        Some(opentelemetry::Value::Array(opentelemetry::Array::String(
            vec!["stop".into()]
        )))
    );
    Ok(())
}

#[tokio::test]
async fn a_host_provider_id_is_not_a_standard_one() -> Result<()> {
    // `acme` speaks an OpenAI-shaped wire, but it is not OpenAI: the standard
    // attribute stays unset and the host's own id is kept as a custom one.
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let model = norte_core::ModelRef::new(
        "acme".parse().expect("provider"),
        "gpt-5".parse().expect("model"),
    );
    let request = ModelRequest::new(model, vec![Message::user("hello")]);
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let continuation = Fixed {
        events: || vec![Ok(finish())],
    };
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let stream = stack
        .run(&context(), request, &continuation)
        .await
        .expect("forwarded");
    let _: Vec<_> = stream.collect().await;
    let spans = sdk.spans();
    let span = &spans[0];
    let attribute = |key: &str| {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    };
    assert_eq!(attribute("gen_ai.provider.name"), None);
    assert_eq!(attribute("norte.provider").as_deref(), Some("acme"));
    Ok(())
}

#[tokio::test]
async fn usage_after_finish_is_kept_and_recorded_once() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new().with_provider_name("openai"));
    let events = || {
        vec![
            // The provider repeats its snapshot: the last one is the whole count.
            Ok(StreamEvent::Usage(usage(1000, 50))),
            Ok(StreamEvent::Usage(usage(1000, 100))),
            Ok(finish()),
            Ok(StreamEvent::Usage(usage(1000, 150))),
            Ok(StreamEvent::ResponseMetadata {
                http_status: Some(200),
                retry_count: Some(1),
                resolved_model: Some("gpt-5-2025".to_owned()),
                provider_request_id: Some("req-1".to_owned()),
                provider_response_id: Some("resp-1".to_owned()),
                provider_conversation_id: None,
            }),
        ]
    };
    let _ = run(&sdk, events).await;
    let spans = sdk.spans();
    let span = &spans[0];
    let attribute = |key: &str| {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    };
    assert_eq!(
        attribute("gen_ai.usage.input_tokens").as_deref(),
        Some("1000"),
        "a snapshot is not summed"
    );
    assert_eq!(
        attribute("gen_ai.usage.output_tokens").as_deref(),
        Some("150"),
        "the usage after Finish is the final one"
    );
    assert_eq!(attribute("gen_ai.response.id").as_deref(), Some("resp-1"));
    assert_eq!(
        attribute("gen_ai.response.model").as_deref(),
        Some("gpt-5-2025")
    );
    assert!(
        attribute("gen_ai.response.time_to_first_chunk").is_none(),
        "no chunk arrived: a usage event is not one"
    );

    let metrics = sdk.metrics();
    let input = metrics
        .iter()
        .find(|metric| metric.name == "gen_ai.client.inference.usage.input_tokens")
        .expect("input tokens");
    assert_eq!(input.points.len(), 1, "one measurement per operation");
    assert_eq!(input.points[0].value, 1000.0);
    let output = metrics
        .iter()
        .find(|metric| metric.name == "gen_ai.client.inference.usage.output_tokens")
        .expect("output tokens");
    assert_eq!(output.points[0].value, 150.0, "not 300");
    Ok(())
}

#[tokio::test]
async fn the_time_to_first_chunk_is_the_first_content_event() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let _ = run(&sdk, || {
        vec![
            // A start event is not a chunk, nor is a metadata event.
            Ok(StreamEvent::TextStart { index: 0 }),
            Ok(StreamEvent::ResponseMetadata {
                http_status: Some(200),
                retry_count: None,
                resolved_model: None,
                provider_request_id: None,
                provider_response_id: None,
                provider_conversation_id: None,
            }),
            Ok(StreamEvent::TextDelta {
                index: 0,
                text: "Hello".to_owned(),
            }),
            Ok(finish()),
        ]
    })
    .await;
    let spans = sdk.spans();
    let value = spans[0]
        .attributes
        .iter()
        .find(|kv| kv.key.as_str() == "gen_ai.response.time_to_first_chunk")
        .map(|kv| kv.value.to_string());
    assert!(value.is_some(), "the text delta is the first chunk");
    let metrics = sdk.metrics();
    let first_chunk = metrics
        .iter()
        .find(|metric| metric.name == "gen_ai.client.inference.time_to_first_chunk")
        .expect("the metric follows the attribute");
    assert_eq!(first_chunk.unit, "s", "a duration is in seconds");
    let point = &first_chunk.points[0];
    assert_eq!(point.count, 1, "one measurement for one operation");
    assert!(
        point
            .attributes
            .iter()
            .any(|(name, _)| name == "gen_ai.operation.name"),
        "the bounded dimensions are there"
    );
    Ok(())
}

#[tokio::test]
async fn the_per_event_metric_is_recorded_for_every_event_after_the_first() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new().with_provider_name("openai"));
    let _ = run(&sdk, || {
        vec![
            Ok(StreamEvent::TextDelta {
                index: 0,
                text: "one".to_owned(),
            }),
            Ok(StreamEvent::TextDelta {
                index: 0,
                text: "two".to_owned(),
            }),
            Ok(StreamEvent::TextDelta {
                index: 0,
                text: "three".to_owned(),
            }),
            Ok(finish()),
        ]
    })
    .await?;
    let metrics = sdk.metrics();
    let per_event = metrics
        .iter()
        .find(|metric| metric.name == "norte.stream.time_per_output_event")
        .ok_or_else(|| Error::Codec("no per-event metric".to_owned()))?;
    // The first event has no previous one to measure from, so two gaps are
    // recorded for three events.
    assert_eq!(per_event.points[0].count, 2);
    // It is Norte's own interval between neutral events, never the
    // convention's chunk interval, which one provider event can split.
    assert!(
        !metrics
            .iter()
            .any(|metric| metric.name == "gen_ai.client.inference.time_per_output_chunk"),
        "a neutral event is not a provider chunk"
    );
    // Its dimensions are bounded: the operation and the provider identity.
    // The outcome is not one: the interval is recorded while the stream is
    // still running, so there is no outcome yet.
    let names: Vec<&str> = per_event.points[0]
        .attributes
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(names, vec!["gen_ai.operation.name", "gen_ai.provider.name"]);
    Ok(())
}

#[tokio::test]
async fn no_usage_records_no_token_metric() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let _ = run(&sdk, || vec![Ok(finish())]).await?;
    let metrics = sdk.metrics();
    assert!(
        !metrics
            .iter()
            .any(|metric| metric.name.contains("input_tokens")),
        "an unknown usage is not a zero: {metrics:?}",
        metrics = metrics.iter().map(|m| m.name.clone()).collect::<Vec<_>>()
    );
    assert!(
        metrics
            .iter()
            .any(|metric| metric.name == "gen_ai.client.inference.duration"),
        "the duration is recorded whatever the usage"
    );
    Ok(())
}

#[tokio::test]
async fn a_zero_usage_is_a_zero() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let _ = run(&sdk, || {
        vec![Ok(StreamEvent::Usage(usage(0, 0))), Ok(finish())]
    })
    .await;
    let metrics = sdk.metrics();
    let input = metrics
        .iter()
        .find(|metric| metric.name == "gen_ai.client.inference.usage.input_tokens")
        .expect("a reported zero is reported");
    assert_eq!(input.points[0].value, 0.0);
    Ok(())
}
