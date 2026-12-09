//! Trace propagation into a request's headers: what it writes, what it
//! removes, and what it leaves alone when the host did not enable it.

mod support;

use std::sync::Arc;

use futures_util::StreamExt;
use norte_http::HttpTransport;
use support::scripted::{ScriptedTransport, request};
use support::sdk::TestTelemetry;

/// Sends `headers` through the decorator with `propagation`, and returns the
/// headers the inner transport received.
async fn sent(
    headers: &[(&str, &str)],
    propagation: norte_otel::Propagation,
) -> norte_core::Result<std::collections::BTreeMap<String, String>> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one"]);
    let scripted = inner.clone();
    let otel = norte_otel::OtelTransport::new(Arc::new(inner), sdk.telemetry.clone())
        .with_propagation(propagation);
    let mut original = request()?;
    for (name, value) in headers {
        original.default_headers.append(*name, *value)?;
    }
    let response = otel.send(original).await?;
    let _: Vec<_> = response.body.collect().await;
    Ok(scripted
        .requests()
        .first()
        .map(|request| request.profile_headers.clone())
        .unwrap_or_default())
}

#[tokio::test]
async fn a_mixed_case_traceparent_is_replaced_not_kept_beside() -> norte_core::Result<()> {
    let headers = sent(
        &[("Traceparent", "00-stale"), ("TRACESTATE", "stale=1")],
        norte_otel::Propagation::TraceContext,
    )
    .await?;
    let traceparents: Vec<_> = headers
        .keys()
        .filter(|key| key.eq_ignore_ascii_case("traceparent"))
        .collect();
    assert_eq!(traceparents.len(), 1, "{headers:?}");
    assert_eq!(traceparents[0], "traceparent");
    let value = headers.get("traceparent").expect("written");
    assert!(value.starts_with("00-"), "{value}");
    let tracestates: Vec<_> = headers
        .keys()
        .filter(|key| key.eq_ignore_ascii_case("tracestate"))
        .collect();
    assert!(
        tracestates.is_empty(),
        "the new context has no tracestate, so the old one is not kept: {headers:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_lowercase_traceparent_is_replaced() -> norte_core::Result<()> {
    let headers = sent(
        &[("traceparent", "00-stale")],
        norte_otel::Propagation::TraceContext,
    )
    .await?;
    assert_eq!(headers.len(), 1, "{headers:?}");
    assert_ne!(
        headers.get("traceparent").map(String::as_str),
        Some("00-stale")
    );
    Ok(())
}

#[tokio::test]
async fn nothing_is_written_when_propagation_is_disabled() -> norte_core::Result<()> {
    let headers = sent(
        &[("Traceparent", "00-stale"), ("x-other", "kept")],
        norte_otel::Propagation::Disabled,
    )
    .await?;
    // Header names are case-insensitive, so the map stores them lowercase; what
    // matters is that the host's value is untouched and nothing was added.
    assert_eq!(
        headers.get("traceparent").map(String::as_str),
        Some("00-stale"),
        "the host's header is untouched"
    );
    assert_eq!(headers.get("x-other").map(String::as_str), Some("kept"));
    assert_eq!(headers.len(), 2, "no header is added: {headers:?}");
    Ok(())
}

#[tokio::test]
async fn the_flags_of_the_span_are_the_written_ones() -> norte_core::Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one"]);
    let scripted = inner.clone();
    let otel = norte_otel::OtelTransport::new(Arc::new(inner), sdk.telemetry.clone())
        .with_propagation(norte_otel::Propagation::TraceContext);
    let response = otel.send(request()?).await?;
    let _: Vec<_> = response.body.collect().await;
    let headers = scripted
        .requests()
        .first()
        .map(|request| request.profile_headers.clone())
        .unwrap_or_default();
    let Some(traceparent) = headers.get("traceparent") else {
        return Err(norte_core::Error::Other("no traceparent".to_owned()));
    };
    let span = sdk.spans();
    let flags = traceparent
        .rsplit('-')
        .next()
        .and_then(|flags| u8::from_str_radix(flags, 16).ok());
    assert_eq!(
        flags,
        Some(span[0].span_context.trace_flags().to_u8()),
        "{traceparent}"
    );
    assert_eq!(
        traceparent.split('-').nth(1),
        Some(span[0].span_context.trace_id().to_string().as_str())
    );
    Ok(())
}

#[tokio::test]
async fn request_headers_cannot_override_the_new_trace_context() -> norte_core::Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&[]);
    let scripted = inner.clone();
    let otel = norte_otel::OtelTransport::new(Arc::new(inner), sdk.telemetry.clone())
        .with_propagation(norte_otel::Propagation::TraceContext);
    let mut original = request()?;
    original.default_headers.append("Tracestate", "old=1")?;
    original.headers.append("Traceparent", "stale-context")?;
    original.headers.append("traceSTATE", "stale=1")?;
    original.headers.append("x-operation", "kept")?;
    let _: Vec<_> = otel.send(original).await?.body.collect().await;
    let requests = scripted.requests();
    let seen = requests.first().expect("a single send");
    assert!(
        seen.profile_headers
            .get("traceparent")
            .is_some_and(|value| value.starts_with("00-"))
    );
    assert!(!seen.profile_headers.contains_key("tracestate"));
    assert_eq!(seen.operation_headers.get("traceparent"), None);
    assert_eq!(seen.operation_headers.get("tracestate"), None);
    assert_eq!(seen.operation_headers.get("x-operation"), Some("kept"));
    Ok(())
}
