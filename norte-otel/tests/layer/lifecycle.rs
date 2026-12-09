//! How an operation ends: a failure that never opened a stream, an unchanged stream, and one dropped early.

use std::sync::Arc;

use norte_core::{
    Continuation, Layer, LayerContext, ModelRequest, ModelStream, Result, StreamEvent,
};

use super::shared::*;

#[tokio::test]
async fn an_opening_failure_is_an_error_span_and_the_same_error() -> Result<()> {
    struct Failing;

    #[async_trait::async_trait]
    impl Continuation for Failing {
        async fn call(
            &self,
            _context: &LayerContext,
            _request: ModelRequest,
        ) -> Result<ModelStream> {
            Err(norte_core::Error::provider(norte_core::ProviderError::new(
                norte_core::ProviderErrorKind::RateLimited,
                "slow down",
            )))
        }
    }

    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let Err(error) = stack.run(&context(), request()?, &Failing).await else {
        panic!("the inner failure must be returned")
    };
    assert!(error.to_string().contains("slow down"), "{error}");
    let spans = sdk.spans();
    assert_eq!(spans.len(), 1, "the failed span is exported once");
    let span = &spans[0];
    assert!(matches!(
        span.status,
        opentelemetry::trace::Status::Error { .. }
    ));
    assert!(
        span.attributes
            .iter()
            .any(|kv| kv.key.as_str() == "error.type" && kv.value.to_string() == "ratelimited")
    );
    // The duration of the failed operation is still recorded.
    assert!(
        sdk.metrics()
            .iter()
            .any(|metric| metric.name == "gen_ai.client.inference.duration")
    );
    Ok(())
}

#[tokio::test]
async fn the_stream_events_are_unchanged() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let events = || {
        vec![
            Ok(StreamEvent::TextStart { index: 0 }),
            Ok(StreamEvent::TextDelta {
                index: 0,
                text: "hi".to_owned(),
            }),
            Ok(StreamEvent::Continuity {
                index: 0,
                fragment: norte_core::ContinuityFragment::new(
                    norte_core::WireFamily::new("openai.chat").expect("family"),
                    norte_core::ContinuityScope::Any,
                    1,
                    norte_core::ContinuitySemantics::Replace,
                    b"opaque".to_vec(),
                ),
            }),
            Ok(finish()),
        ]
    };
    let expected = events();
    let got = run(&sdk, events).await?;
    assert_eq!(got.len(), expected.len());
    for (got, expected) in got.iter().zip(&expected) {
        assert_eq!(got.as_ref().ok(), expected.as_ref().ok());
    }
    Ok(())
}

#[tokio::test]
async fn a_stream_dropped_early_is_still_finalized() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let continuation = Fixed {
        events: || {
            vec![
                Ok(StreamEvent::TextDelta {
                    index: 0,
                    text: "first".to_owned(),
                }),
                Ok(finish()),
            ]
        },
    };
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let mut stream = stack
        .run(&context(), request()?, &continuation)
        .await
        .expect("forwarded");
    assert!(stream.next().await.is_some());
    drop(stream);
    assert_eq!(sdk.spans().len(), 1, "the dropped stream ended its span");
    Ok(())
}

#[tokio::test]
async fn a_transport_failure_inside_the_turn_is_an_error() -> Result<()> {
    // A continuation that calls a transport that fails before a response: the
    // layer sees the error where it happened, as a failed operation.
    struct CallsFailingHttp;

    #[async_trait::async_trait]
    impl Continuation for CallsFailingHttp {
        async fn call(
            &self,
            _context: &LayerContext,
            _request: ModelRequest,
        ) -> Result<ModelStream> {
            let inner = crate::support::scripted::ScriptedTransport::new(
                crate::support::scripted::Answer::Failure("connection refused"),
            );
            let transport = norte_otel::OtelTransport::new(
                Arc::new(inner),
                crate::support::sdk::TestTelemetry::new(norte_otel::OtelConfig::new())
                    .telemetry
                    .clone(),
            );
            transport.send(crate::support::scripted::request()?).await?;
            Ok(Box::pin(futures_util::stream::iter(vec![Ok(finish())])))
        }
    }

    use norte_http::HttpTransport as _;

    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let Err(error) = stack.run(&context(), request()?, &CallsFailingHttp).await else {
        panic!("the transport failure must reach the layer")
    };
    assert!(error.to_string().contains("connection refused"), "{error}");
    let spans = sdk.spans();
    assert!(
        spans
            .iter()
            .any(|span| matches!(span.status, opentelemetry::trace::Status::Error { .. })),
        "the failed operation is an error span"
    );
    Ok(())
}

#[tokio::test]
async fn finish_followed_by_an_error_is_a_failure() -> Result<()> {
    // A provider that closes with a transport error after its finish event:
    // the operation did not complete, whatever it had already streamed.
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let _ = run(&sdk, || {
        vec![
            Ok(finish()),
            Err(norte_core::Error::provider(norte_core::ProviderError::new(
                norte_core::ProviderErrorKind::Transport,
                "dropped",
            ))),
        ]
    })
    .await?;
    let spans = sdk.spans();
    assert!(matches!(
        spans[0].status,
        opentelemetry::trace::Status::Error { .. }
    ));
    let duration = metric_points(&sdk, "gen_ai.client.inference.duration");
    let outcome = duration.first().and_then(|(attributes, _, _)| {
        attributes
            .iter()
            .find(|(name, _)| name == "norte.outcome")
            .map(|(_, value)| value.as_str())
    });
    assert_eq!(outcome, Some("failed"));
    Ok(())
}

#[tokio::test]
async fn a_partial_stream_dropped_without_error_is_abandoned() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let continuation = Fixed {
        events: || {
            vec![
                Ok(norte_core::StreamEvent::TextDelta {
                    index: 0,
                    text: "half".to_owned(),
                }),
                Ok(norte_core::StreamEvent::TextDelta {
                    index: 0,
                    text: "more".to_owned(),
                }),
            ]
        },
    };
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let mut stream = stack
        .run(&context(), request()?, &continuation)
        .await
        .expect("forwarded");
    assert!(stream.next().await.is_some());
    drop(stream);
    let points = metric_points(&sdk, "gen_ai.client.inference.duration");
    assert_eq!(points.len(), 1);
    let outcome = points.first().and_then(|(attributes, _, _)| {
        attributes
            .iter()
            .find(|(name, _)| name == "norte.outcome")
            .map(|(_, value)| value.as_str())
    });
    assert_eq!(outcome, Some("abandoned"));
    // The content seen before the drop is still measured.
    let first_chunk = metric_points(&sdk, "gen_ai.client.inference.time_to_first_chunk");
    assert_eq!(first_chunk.len(), 1);
    Ok(())
}
