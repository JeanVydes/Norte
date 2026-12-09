//! The HTTP decorator: the span it exports, the metrics it records, and the
//! request and body it hands on unchanged.

mod support;

use std::sync::Arc;

use futures_util::StreamExt;
use norte_http::HttpTransport;
use opentelemetry::trace::{SpanKind, Status};

use support::scripted::{Recorded, ScriptedTransport, request};
use support::sdk::TestTelemetry;

fn transport(inner: ScriptedTransport, sdk: &TestTelemetry) -> norte_otel::OtelTransport {
    norte_otel::OtelTransport::new(Arc::new(inner), sdk.telemetry.clone())
}

#[tokio::test]
async fn a_streamed_response_exports_one_span_and_its_bytes() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one", "two"]);
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("response");
    let body: Vec<_> = response.body.collect().await;
    assert_eq!(body.len(), 2, "both chunks arrive");

    let spans = sdk.spans();
    assert_eq!(spans.len(), 1, "one span for one logical operation");
    let span = &spans[0];
    assert_eq!(span.span_kind, SpanKind::Client);
    assert_eq!(span.name, "POST");
    let attribute = |key: &str| {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    };
    assert_eq!(attribute("http.request.method").as_deref(), Some("POST"));
    assert_eq!(attribute("server.address").as_deref(), Some("127.0.0.1"));
    assert_eq!(attribute("server.port").as_deref(), Some("8080"));
    assert_eq!(attribute("url.scheme").as_deref(), Some("http"));
    assert_eq!(
        attribute("http.response.status_code").as_deref(),
        Some("200")
    );
    assert_eq!(
        attribute("norte.http.request_id").as_deref(),
        Some("req-42")
    );
    assert!(
        matches!(span.status, Status::Unset | Status::Ok),
        "{:?}",
        span.status
    );
}

#[tokio::test]
async fn an_empty_body_is_one_span_with_no_bytes() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::new(support::scripted::Answer::Response {
        head: norte_http::HttpHead::default(),
        chunks: Vec::new(),
    });
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("response");
    let body: Vec<_> = response.body.collect().await;
    assert!(body.is_empty());
    assert_eq!(sdk.spans().len(), 1);
}

#[tokio::test]
async fn a_transport_failure_is_an_error_span_and_the_same_error() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::new(support::scripted::Answer::Failure("connection refused"));
    let error = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect_err("failure");
    assert!(error.to_string().contains("connection refused"), "{error}");
    let spans = sdk.spans();
    assert_eq!(spans.len(), 1);
    assert!(
        matches!(spans[0].status, Status::Error { .. }),
        "{:?}",
        spans[0].status
    );
    assert!(
        spans[0]
            .attributes
            .iter()
            .any(|kv| kv.key.as_str() == "error.type")
    );
}

#[tokio::test]
async fn a_body_error_after_headers_is_a_failure_status() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::new(support::scripted::Answer::Response {
        head: norte_http::HttpHead::default(),
        chunks: vec![
            Ok(bytes::Bytes::from_static(b"first")),
            Err((
                norte_core::ProviderErrorKind::Transport,
                "the connection dropped",
            )),
        ],
    });
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("headers");
    let body: Vec<_> = response.body.collect().await;
    assert_eq!(body.len(), 2, "the error is yielded as it is");
    assert!(body[1].is_err());
    let spans = sdk.spans();
    assert_eq!(spans.len(), 1);
    assert!(
        matches!(spans[0].status, Status::Error { .. }),
        "a body that failed is not reported as a success: {:?}",
        spans[0].status
    );
}

#[tokio::test]
async fn a_body_dropped_early_still_ends_its_span() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one", "two", "three"]);
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("response");
    let mut body = response.body;
    assert!(body.next().await.is_some(), "one chunk");
    drop(body);
    let spans = sdk.spans();
    assert_eq!(spans.len(), 1, "the dropped body finalized the span");
}

#[tokio::test]
async fn the_inner_transport_receives_the_same_request() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one"]);
    let scripted = inner.clone();
    let original = request().expect("request");
    let expected = Recorded::from(&original);
    let response = transport(inner, &sdk)
        .send(original)
        .await
        .expect("response");
    let _: Vec<_> = response.body.collect().await;
    let sent = scripted.requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].path, expected.path);
    assert_eq!(sent[0].accept, expected.accept);
    assert!(
        sent[0].profile_headers.is_empty(),
        "no propagation header when it is disabled"
    );
}

#[tokio::test]
async fn trace_context_is_injected_only_when_enabled() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one"]);
    let scripted = inner.clone();
    let otel = transport(inner, &sdk).with_propagation(norte_otel::Propagation::TraceContext);
    let response = otel
        .send(request().expect("request"))
        .await
        .expect("response");
    let _: Vec<_> = response.body.collect().await;
    let sent = scripted.requests();
    let traceparent = sent[0]
        .profile_headers
        .get("traceparent")
        .expect("the enabled propagation writes traceparent");
    assert!(traceparent.starts_with("00-"), "{traceparent}");
    assert!(
        !sent[0].profile_headers.contains_key("tracestate"),
        "no tracestate when the context has none"
    );
}

#[tokio::test]
async fn an_existing_traceparent_is_replaced_not_duplicated() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one"]);
    let scripted = inner.clone();
    let otel = transport(inner, &sdk).with_propagation(norte_otel::Propagation::TraceContext);
    let mut original = request().expect("request");
    original
        .default_headers
        .append("traceparent", "00-stale")
        .expect("header");
    let response = otel.send(original).await.expect("response");
    let _: Vec<_> = response.body.collect().await;
    let sent = scripted.requests();
    let headers = &sent[0].profile_headers;
    assert_eq!(
        headers.keys().filter(|key| *key == "traceparent").count(),
        1,
        "a header is a map entry, so there is one, and it is the new one"
    );
    assert_ne!(
        headers.get("traceparent").map(String::as_str),
        Some("00-stale")
    );
}

#[tokio::test]
async fn the_metrics_of_one_operation_are_recorded_once() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one", "two"]);
    let response = transport(inner, &sdk)
        .send(request().expect("request"))
        .await
        .expect("response");
    let _: Vec<_> = response.body.collect().await;
    let metrics = sdk.metrics();
    let duration = metrics
        .iter()
        .find(|metric| metric.name == "http.client.request.duration")
        .expect("the duration metric");
    assert_eq!(duration.unit, "s");
    assert_eq!(
        duration.points.len(),
        1,
        "one measurement, not one per chunk"
    );
    let point = &duration.points[0];
    assert_eq!(point.count, 1);
    let attribute = |key: &str| {
        point
            .attributes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(attribute("http.request.method"), Some("POST"));
    assert_eq!(attribute("server.address"), Some("127.0.0.1"));
    assert_eq!(attribute("server.port"), Some("8080"));
    assert_eq!(attribute("http.response.status_code"), Some("200"));
    // The dimensions are bounded: no request id, no path, no URL.
    assert!(
        !point
            .attributes
            .iter()
            .any(|(key, _)| key.contains("request_id"))
    );
    assert!(
        !point
            .attributes
            .iter()
            .any(|(_, value)| value.contains("req-42") || value.contains("/v1/events"))
    );
    let bytes = metrics
        .iter()
        .find(|metric| metric.name == "norte.http.received_body_bytes")
        .expect("the bytes metric");
    assert!(bytes.points[0].value >= 6.0, "{:?}", bytes.points[0].value);
}

#[tokio::test]
async fn the_path_is_never_an_attribute() {
    // The endpoint the span reads is the server; the path may hold a model id
    // or a key, so it is not a dimension.
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one"]);
    let original = request().expect("request");
    let url = original
        .url()
        .join("model/anthropic.claude/converse-stream")
        .expect("url");
    let original = original.with_url(url).expect("same origin");
    let response = transport(inner, &sdk)
        .send(original)
        .await
        .expect("response");
    let _: Vec<_> = response.body.collect().await;
    let spans = sdk.spans();
    let rendered: Vec<String> = spans[0]
        .attributes
        .iter()
        .map(|kv| kv.value.to_string())
        .collect();
    assert!(
        !rendered.iter().any(|value| value.contains("anthropic")),
        "the model id is in the path, not in the attributes: {rendered:?}"
    );
}
