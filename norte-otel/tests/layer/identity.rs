//! Provider and model identity on metrics: the host's own provider is never
//! replaced by a vendor this crate invented, the override is honoured, and the
//! requested model survives when the provider reports no resolved one.

use std::sync::Arc;

use norte_core::Layer;

use super::shared::*;

/// Runs one request with `config` and returns the duration metric's attributes.
async fn duration_attributes(
    config: norte_otel::OtelConfig,
    events: fn() -> Vec<std::result::Result<norte_core::StreamEvent, norte_core::Error>>,
) -> norte_core::Result<Vec<(String, String)>> {
    let sdk = TestTelemetry::new(config);
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let stream = stack.run(&context(), request()?, &Fixed { events }).await?;
    let _: Vec<_> = stream.collect().await;
    Ok(metric_points(&sdk, "gen_ai.client.inference.duration")
        .first()
        .map(|(attributes, _, _)| attributes.clone())
        .unwrap_or_default())
}

fn named<'a>(attributes: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

#[tokio::test]
async fn the_host_provider_is_the_metric_dimension_without_an_override() -> norte_core::Result<()> {
    let attributes =
        duration_attributes(norte_otel::OtelConfig::new(), || vec![Ok(finish())]).await?;
    assert_eq!(named(&attributes, "norte.provider"), Some("openai"));
    assert_eq!(
        named(&attributes, "gen_ai.provider.name"),
        None,
        "a host id is not a standard provider name: {attributes:?}"
    );
    Ok(())
}

#[tokio::test]
async fn the_override_is_the_standard_dimension() -> norte_core::Result<()> {
    let attributes = duration_attributes(
        norte_otel::OtelConfig::new().with_provider_name("openai"),
        || vec![Ok(finish())],
    )
    .await?;
    assert_eq!(named(&attributes, "gen_ai.provider.name"), Some("openai"));
    Ok(())
}

#[tokio::test]
async fn the_requested_model_survives_without_a_resolved_one() -> norte_core::Result<()> {
    let attributes = duration_attributes(
        norte_otel::OtelConfig::new().with_model_in_metrics(true),
        || vec![Ok(finish())],
    )
    .await?;
    assert_eq!(named(&attributes, "gen_ai.request.model"), Some("gpt-5"));
    assert_eq!(named(&attributes, "gen_ai.response.model"), None);
    Ok(())
}

#[tokio::test]
async fn the_resolved_model_is_reported_beside_the_requested_one() -> norte_core::Result<()> {
    let attributes = duration_attributes(
        norte_otel::OtelConfig::new().with_model_in_metrics(true),
        || {
            vec![
                Ok(norte_core::StreamEvent::ResponseMetadata {
                    http_status: None,
                    retry_count: None,
                    resolved_model: Some("gpt-5-2025".to_owned()),
                    provider_request_id: None,
                    provider_response_id: None,
                    provider_conversation_id: None,
                }),
                Ok(finish()),
            ]
        },
    )
    .await?;
    assert_eq!(named(&attributes, "gen_ai.request.model"), Some("gpt-5"));
    assert_eq!(
        named(&attributes, "gen_ai.response.model"),
        Some("gpt-5-2025")
    );
    Ok(())
}

#[tokio::test]
async fn the_model_is_not_a_dimension_unless_the_host_allows_it() -> norte_core::Result<()> {
    let attributes =
        duration_attributes(norte_otel::OtelConfig::new(), || vec![Ok(finish())]).await?;
    assert_eq!(named(&attributes, "gen_ai.request.model"), None);
    Ok(())
}

#[tokio::test]
async fn the_outcome_is_a_bounded_dimension() -> norte_core::Result<()> {
    let attributes =
        duration_attributes(norte_otel::OtelConfig::new(), || vec![Ok(finish())]).await?;
    assert_eq!(named(&attributes, "norte.outcome"), Some("completed"));
    Ok(())
}

#[tokio::test]
async fn a_resolved_model_is_not_a_dimension_when_the_model_is_disabled() -> norte_core::Result<()>
{
    let attributes = duration_attributes(norte_otel::OtelConfig::new(), || {
        vec![
            Ok(norte_core::StreamEvent::ResponseMetadata {
                http_status: None,
                retry_count: None,
                resolved_model: Some("gpt-5-2025".to_owned()),
                provider_request_id: None,
                provider_response_id: None,
                provider_conversation_id: None,
            }),
            Ok(finish()),
        ]
    })
    .await?;
    assert_eq!(named(&attributes, "gen_ai.request.model"), None);
    assert_eq!(
        named(&attributes, "gen_ai.response.model"),
        None,
        "disabling model dimensions disables both of them: {attributes:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_standard_provider_override_replaces_the_host_id_on_metrics() -> norte_core::Result<()> {
    // Deliberate: with a standard name the metric dimension is that name, so
    // several host profiles that are the same commercial provider aggregate
    // together. The span keeps both identities; a metric keeps one to stay
    // bounded.
    let attributes = duration_attributes(
        norte_otel::OtelConfig::new().with_provider_name("openai"),
        || vec![Ok(finish())],
    )
    .await?;
    assert_eq!(named(&attributes, "gen_ai.provider.name"), Some("openai"));
    assert_eq!(named(&attributes, "norte.provider"), None);
    Ok(())
}

#[tokio::test]
async fn the_event_interval_follows_the_model_policy() -> norte_core::Result<()> {
    // The incremental histogram is recorded while the stream runs, so it can
    // only carry the requested model, and only when the host enabled model
    // dimensions: the same policy as every other inference metric.
    let events = || {
        vec![
            Ok(norte_core::StreamEvent::TextDelta {
                index: 0,
                text: "one".to_owned(),
            }),
            Ok(norte_core::StreamEvent::TextDelta {
                index: 0,
                text: "two".to_owned(),
            }),
        ]
    };
    for (enabled, expected) in [(false, None), (true, Some("gpt-5"))] {
        let sdk = TestTelemetry::new(norte_otel::OtelConfig::new().with_model_in_metrics(enabled));
        let _ = run(&sdk, events).await;
        let interval = metric_points(&sdk, "norte.stream.time_per_output_event");
        let attributes = interval
            .first()
            .map(|(attributes, _, _)| attributes.clone())
            .unwrap_or_default();
        assert_eq!(
            named(&attributes, "gen_ai.request.model"),
            expected,
            "model_in_metrics = {enabled}: {attributes:?}"
        );
        assert_eq!(
            named(&attributes, "gen_ai.response.model"),
            None,
            "the resolved model is not known when the first interval is recorded"
        );
    }
    Ok(())
}

#[tokio::test]
async fn the_inference_span_carries_its_outcome() -> norte_core::Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let _ = run(&sdk, || vec![Ok(finish())]).await;
    let spans = sdk.spans();
    let outcome = attribute(&spans[0], "norte.outcome");
    assert_eq!(outcome.as_deref(), Some("completed"));
    Ok(())
}
