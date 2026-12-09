//! The transport's measurements and its classification: one clock for the
//! whole operation, no timing for a stage that never happened, the error's own
//! metadata kept, and a non-success status reported even when the transport
//! did not fail.

mod support;

use std::sync::Arc;

use futures_util::StreamExt;
use norte_core::{Error, ProviderError, ProviderErrorKind};
use norte_http::HttpTransport;

use support::scripted::{Answer, ScriptedTransport, request};
use support::sdk::TestTelemetry;

fn transport(inner: ScriptedTransport, sdk: &TestTelemetry) -> norte_otel::OtelTransport {
    norte_otel::OtelTransport::new(Arc::new(inner), sdk.telemetry.clone())
}

/// Every exported value of one metric, as attribute pairs and value.
fn points(sdk: &TestTelemetry, name: &str) -> Vec<(Vec<(String, String)>, f64)> {
    sdk.metrics()
        .iter()
        .filter(|metric| metric.name == name)
        .flat_map(|metric| metric.points.iter())
        .map(|point| (point.attributes.clone(), point.value))
        .collect()
}

fn named<'a>(attributes: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

#[tokio::test]
async fn the_first_body_chunk_counts_the_opening_and_the_headers() {
    // The body arrives after the send; the first chunk's time is measured from
    // the send, not from the moment the headers came back.
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = support::scripted::ScriptedTransport::new(Answer::Response {
        head: norte_http::HttpHead::default(),
        chunks: vec![Ok(bytes::Bytes::from_static(b"first"))],
    });
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("response");
    let _: Vec<_> = response.body.collect().await;
    let first = points(&sdk, "norte.http.time_to_first_body_chunk");
    let headers = points(&sdk, "norte.http.time_to_headers");
    assert_eq!(first.len(), 1);
    assert_eq!(headers.len(), 1);
    assert!(
        first
            .first()
            .is_some_and(|(_, first)| *first >= headers.first().map_or(0.0, |(_, h)| *h)),
        "the first chunk cannot precede the headers: {first:?} vs {headers:?}"
    );
}

#[tokio::test]
async fn a_failed_send_claims_no_header_timing() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::new(Answer::Failure("connection refused"));
    assert!(
        transport(inner, &sdk)
            .send(request().expect("request"))
            .await
            .is_err()
    );
    assert_eq!(
        points(&sdk, "norte.http.time_to_headers").len(),
        0,
        "no headers arrived, so no time to headers is recorded"
    );
    assert!(
        points(&sdk, "http.client.request.duration").len() == 1,
        "the whole duration is recorded even when it failed"
    );
}

#[tokio::test]
async fn a_provider_error_keeps_its_status_and_retries() {
    struct Failing;
    #[async_trait::async_trait]
    impl norte_http::HttpTransport for Failing {
        fn send(&self, _: norte_http::HttpRequest) -> norte_http::port::TransportFuture<'_> {
            Box::pin(async {
                Err(Error::provider(
                    ProviderError::new(ProviderErrorKind::RateLimited, "slow down")
                        .with_status(429)
                        .with_transport_retries(3),
                ))
            })
        }
    }
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let otel = norte_otel::OtelTransport::new(Arc::new(Failing), sdk.telemetry.clone());
    assert!(otel.send(request().expect("request")).await.is_err());
    let duration = points(&sdk, "http.client.request.duration");
    let (attributes, _) = duration.first().cloned().unwrap_or_default();
    assert_eq!(named(&attributes, "http.response.status_code"), Some("429"));
    assert_eq!(named(&attributes, "error.type"), Some("ratelimited"));
    let retries = points(&sdk, "norte.http.transport_retries");
    assert_eq!(retries.len(), 1, "the transport's retries are kept");
    assert_eq!(retries.first().map(|(_, value)| *value), Some(3.0));
}

#[tokio::test]
async fn a_non_success_status_is_an_error_span_even_when_returned_as_ok() {
    // A transport may hand back the response instead of failing: the span and
    // the metric must still say the HTTP operation was not a success.
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let mut headers = norte_http::Headers::new();
    headers.append("retry-after", "5").expect("header");
    let inner = ScriptedTransport::new(Answer::Response {
        head: norte_http::HttpHead {
            status: 404,
            request_id: None,
            retry_count: 0,
            headers,
        },
        chunks: vec![Ok(bytes::Bytes::from_static(b"not found"))],
    });
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("the port returned the response");
    let _: Vec<_> = response.body.collect().await;
    let spans = sdk.spans();
    assert_eq!(spans.len(), 1);
    assert!(
        matches!(spans[0].status, opentelemetry::trace::Status::Error { .. }),
        "{:?}",
        spans[0].status
    );
    let (attributes, _) = points(&sdk, "http.client.request.duration")
        .first()
        .cloned()
        .unwrap_or_default();
    assert_eq!(named(&attributes, "http.response.status_code"), Some("404"));
    assert_eq!(named(&attributes, "error.type"), Some("404"));
    assert_eq!(
        points(&sdk, "norte.http.retry_after")
            .first()
            .map(|(_, value)| *value),
        Some(5.0)
    );
}

#[tokio::test]
async fn a_success_status_leaves_the_span_unset() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one"]);
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("response");
    let _: Vec<_> = response.body.collect().await;
    let spans = sdk.spans();
    assert!(matches!(
        spans[0].status,
        opentelemetry::trace::Status::Unset
    ));
}

#[tokio::test]
async fn a_dropped_send_is_measured_once_and_claims_no_headers() {
    struct Never;
    #[async_trait::async_trait]
    impl norte_http::HttpTransport for Never {
        fn send(&self, _: norte_http::HttpRequest) -> norte_http::port::TransportFuture<'_> {
            Box::pin(std::future::pending())
        }
    }
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let otel = norte_otel::OtelTransport::new(Arc::new(Never), sdk.telemetry.clone());
    let sending = otel.send(request().expect("request"));
    let polled = futures_util::poll!(sending);
    assert!(matches!(polled, std::task::Poll::Pending));
    drop(polled);
    assert_eq!(sdk.spans().len(), 1, "the cancelled span is exported once");
    let duration = points(&sdk, "http.client.request.duration");
    assert_eq!(duration.len(), 1, "and measured once");
    assert_eq!(
        points(&sdk, "norte.http.time_to_headers").len(),
        0,
        "a cancelled send saw no headers"
    );
    let (attributes, _) = duration.first().cloned().unwrap_or_default();
    assert_eq!(
        named(&attributes, "error.type"),
        None,
        "a cancelled send is not a provider failure"
    );
    assert_eq!(named(&attributes, "norte.outcome"), Some("cancelled"));
}

#[tokio::test]
async fn a_body_dropped_early_is_an_abandoned_outcome() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one", "two", "three"]);
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("response");
    let mut body = response.body;
    assert!(body.next().await.is_some());
    drop(body);
    let (attributes, _) = points(&sdk, "http.client.request.duration")
        .first()
        .cloned()
        .unwrap_or_default();
    assert_eq!(named(&attributes, "norte.outcome"), Some("abandoned"));
    assert_eq!(
        named(&attributes, "error.type"),
        None,
        "an abandonment is not a provider error"
    );
}

#[tokio::test]
async fn a_completed_body_is_a_completed_outcome() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one"]);
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("response");
    let _: Vec<_> = response.body.collect().await;
    let (attributes, _) = points(&sdk, "http.client.request.duration")
        .first()
        .cloned()
        .unwrap_or_default();
    assert_eq!(named(&attributes, "norte.outcome"), Some("completed"));
}

#[tokio::test]
async fn retry_after_of_a_failure_is_on_the_span_and_the_metric() {
    struct Throttled;
    #[async_trait::async_trait]
    impl norte_http::HttpTransport for Throttled {
        fn send(&self, _: norte_http::HttpRequest) -> norte_http::port::TransportFuture<'_> {
            Box::pin(async {
                Err(Error::provider(
                    ProviderError::new(ProviderErrorKind::RateLimited, "slow down")
                        .with_status(429)
                        .with_extension("request_id", "req-failed".into())
                        .with_transport_retries(2)
                        .with_retry_after(std::time::Duration::from_secs(7)),
                ))
            })
        }
    }
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let otel = norte_otel::OtelTransport::new(Arc::new(Throttled), sdk.telemetry.clone());
    assert!(otel.send(request().expect("request")).await.is_err());
    let span = &sdk.spans()[0];
    let attribute = |key: &str| {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    };
    assert_eq!(
        attribute("http.response.status_code").as_deref(),
        Some("429")
    );
    assert_eq!(
        attribute("norte.http.request_id").as_deref(),
        Some("req-failed")
    );
    assert_eq!(attribute("norte.http.retry_after").as_deref(), Some("7"));
    assert_eq!(
        attribute("norte.http.transport_retries").as_deref(),
        Some("2"),
        "the failure's retries reach the span too"
    );
    assert_eq!(attribute("norte.outcome").as_deref(), Some("failed"));
    // The wait is a measurement, not a dimension: it never adds a series to
    // the duration metric.
    let (attributes, _) = points(&sdk, "http.client.request.duration")
        .first()
        .cloned()
        .unwrap_or_default();
    assert_eq!(named(&attributes, "norte.http.retry_after"), None);
    let waits = points(&sdk, "norte.http.retry_after");
    assert_eq!(waits.len(), 1, "it is recorded as its own histogram");
    assert!((waits[0].1 - 7.0).abs() < f64::EPSILON);
}
