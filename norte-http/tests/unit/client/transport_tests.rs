use super::harness::*;
use super::*;
use crate::SseEvent;
use crate::client::STAGE;
use crate::client::body::guard_idle;
use crate::client::body::request_id;
use crate::client::failure::never_reached_provider;
use crate::client::is_transient;
use crate::client::send::delay;
use crate::status::status_error;
use futures_util::StreamExt;
use norte_core::Error;
use norte_core::{ProviderError, ProviderErrorKind};
use serde_json::Value;
use std::time::Duration;

#[test]
fn the_request_id_comes_from_whichever_header_carries_it() {
    let mut headers = reqwest::header::HeaderMap::new();
    assert_eq!(request_id(&headers), None, "no header, no id");
    // Each header on its own, in the order they are tried.
    for (name, value) in [
        ("x-request-id", "req_openai"),
        ("request-id", "req_anthropic"),
        ("x-goog-request-id", "req_google"),
    ] {
        let mut one = reqwest::header::HeaderMap::new();
        one.insert(
            reqwest::header::HeaderName::from_bytes(name.as_bytes()).expect("header"),
            reqwest::header::HeaderValue::from_static(value),
        );
        assert_eq!(request_id(&one).as_deref(), Some(value), "{name}");
    }
    // When several are present the first of the list wins.
    headers.insert(
        reqwest::header::HeaderName::from_static("x-request-id"),
        reqwest::header::HeaderValue::from_static("req_openai"),
    );
    headers.insert(
        reqwest::header::HeaderName::from_static("request-id"),
        reqwest::header::HeaderValue::from_static("req_anthropic"),
    );
    assert_eq!(request_id(&headers).as_deref(), Some("req_openai"));
    // An empty value is not an id.
    headers.insert(
        reqwest::header::HeaderName::from_static("x-request-id"),
        reqwest::header::HeaderValue::from_static(""),
    );
    headers.remove("request-id");
    headers.remove("x-goog-request-id");
    assert_eq!(request_id(&headers), None);
}

#[test]
fn statuses_map_to_the_common_taxonomy() {
    assert_eq!(kind_of(401), ProviderErrorKind::Authentication);
    assert_eq!(kind_of(403), ProviderErrorKind::Permission);
    assert_eq!(kind_of(404), ProviderErrorKind::NotFound);
    assert_eq!(kind_of(429), ProviderErrorKind::RateLimited);
    assert_eq!(kind_of(500), ProviderErrorKind::ServerError);
    assert_eq!(kind_of(503), ProviderErrorKind::ServerError);
    assert_eq!(kind_of(529), ProviderErrorKind::ModelOverloaded);
    assert_eq!(kind_of(400), ProviderErrorKind::InvalidRequest);
}

#[test]
fn vendor_error_body_is_preserved() {
    let body = r#"{"error":{"type":"rate_limit_error","message":"slow down"}}"#;
    let error = status_error(429, body, Some(Duration::from_secs(3)));
    let Error::Provider(provider) = error else {
        panic!("expected a provider error");
    };
    assert_eq!(provider.code.as_deref(), Some("rate_limit_error"));
    assert_eq!(provider.message, "slow down");
    assert_eq!(provider.retry_after, Some(Duration::from_secs(3)));
    assert_eq!(provider.status, Some(429));
}

#[test]
fn a_retry_info_body_supplies_the_delay_without_a_header() {
    let body = r#"{
        "error": {
            "code": 429,
            "message": "quota exceeded",
            "status": "RESOURCE_EXHAUSTED",
            "details": [
                {"@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "RATE_LIMIT_EXCEEDED"},
                {"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": "19.104108766s"}
            ]
        }
    }"#;
    let error = status_error(429, body, None);
    assert_eq!(
        error.retry_after(),
        Some(Duration::from_secs_f64(19.104_108_766))
    );

    let with_header = status_error(429, body, Some(Duration::from_secs(3)));
    assert_eq!(with_header.retry_after(), Some(Duration::from_secs(3)));
}

#[test]
fn transient_kinds_are_the_ones_a_host_may_retry() {
    assert!(is_transient(&status_error(429, "", None)));
    assert!(is_transient(&status_error(502, "", None)));
    assert!(!is_transient(&status_error(401, "", None)));
    assert!(!is_transient(&Error::InvalidInput("x".to_owned())));
}

#[test]
fn exhausted_quota_is_not_transient_but_a_rate_limit_is() {
    let quota = status_error(
        429,
        r#"{"error":{"type":"insufficient_quota","message":"out of quota"}}"#,
        None,
    );
    assert_eq!(
        quota.provider_kind(),
        Some(ProviderErrorKind::QuotaExceeded)
    );
    assert!(!is_transient(&quota));

    let rate = status_error(
        429,
        r#"{"error":{"type":"rate_limit_exceeded","message":"slow down"}}"#,
        None,
    );
    assert_eq!(rate.provider_kind(), Some(ProviderErrorKind::RateLimited));
    assert!(is_transient(&rate));
}

#[test]
fn only_a_connection_that_never_reached_the_provider_is_retried() {
    let client = HttpClient::new().expect("client");

    let connect = transport_error("connect");
    assert!(never_reached_provider(&connect));
    assert_eq!(
        delay(&client, 0, &connect),
        Some(Duration::from_millis(500))
    );
    assert_eq!(delay(&client, 3, &connect), None, "the policy is exhausted");

    let timeout = transport_error("timeout");
    assert!(!never_reached_provider(&timeout));
    assert_eq!(
        delay(&client, 0, &timeout),
        None,
        "the request may be running"
    );

    let rate_limit = status_error(429, "", None);
    assert_eq!(delay(&client, 0, &rate_limit), None, "the host owns it");
}

#[test]
fn a_policy_without_retries_never_backs_off() {
    let client = HttpClient::with_policy(TransportPolicy::without_retries()).expect("client");
    assert_eq!(delay(&client, 0, &transport_error("connect")), None);
    assert_eq!(
        client.policy().stream_idle_timeout,
        TransportPolicy::default().stream_idle_timeout,
        "no retries is not no timeouts"
    );
}

#[tokio::test(start_paused = true)]
async fn a_silent_stream_fails_instead_of_hanging() {
    let stream: SseStream = Box::pin(futures_util::stream::pending());
    let mut guarded = guard_idle(stream, Some(Duration::from_millis(10)));

    let error = guarded
        .next()
        .await
        .expect("an item")
        .expect_err("the idle timeout fires");
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Transport));
    assert!(!never_reached_provider(&error), "a stall is not retried");
    assert!(guarded.next().await.is_none(), "and the stream ends there");
}

#[tokio::test]
async fn a_stream_that_keeps_sending_is_left_alone() {
    let event = SseEvent {
        event: Some("message".to_owned()),
        data: "{}".to_owned(),
        ..SseEvent::default()
    };
    let stream: SseStream = Box::pin(futures_util::stream::iter([Ok(event.clone())]));
    let mut guarded = guard_idle(stream, Some(Duration::from_millis(10)));

    let received = guarded.next().await.expect("an item").expect("no failure");
    assert_eq!(received, event);
    assert!(guarded.next().await.is_none());
}

fn transport_error(stage: &str) -> Error {
    Error::provider(
        ProviderError::new(ProviderErrorKind::Transport, "boom")
            .with_extension(STAGE, Value::from(stage)),
    )
}

fn kind_of(status: u16) -> ProviderErrorKind {
    let error = status_error(status, "", None);
    error.provider_kind().expect("provider kind")
}

#[test]
fn client_builds() {
    assert!(HttpClient::new().is_ok());
}
