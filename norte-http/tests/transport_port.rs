//! A transport of the host's own, built only on the port.
//!
//! The port is what a wasm, edge or test host implements; this case is a host
//! that hands back recorded bytes and checks that the runtime-independent half
//! of the client (`JSON` decoding, `SSE` decoding, the body cap) works without
//! a socket, a runtime or `reqwest`.

#![cfg(not(target_family = "wasm"))]

use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::StreamExt;
use norte_core::{Error, Result};
use norte_http::VendorProfile;
use norte_http::port::{BodyStream, HttpHead, HttpRequest, HttpResponse, HttpTransport};
use norte_http::ported::PortedClient;
use serde_json::json;

/// A transport that answers every request with the same recorded body, and
/// keeps the request it was given.
struct Recorded {
    status: u16,
    chunks: Vec<&'static str>,
    seen: std::sync::Mutex<Option<HttpRequest>>,
}

impl Recorded {
    fn new(status: u16, chunks: Vec<&'static str>) -> Self {
        Self {
            status,
            chunks,
            seen: std::sync::Mutex::new(None),
        }
    }
}

impl HttpTransport for Recorded {
    fn send(
        &self,
        request: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send + '_>> {
        let status = self.status;
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some(request);
        }
        let chunks: Vec<Bytes> = self
            .chunks
            .iter()
            .map(|chunk| Bytes::from(*chunk))
            .collect();
        Box::pin(async move {
            let body: BodyStream =
                Box::pin(futures_util::stream::iter(chunks).map(Ok::<Bytes, Error>));
            Ok(HttpResponse {
                head: HttpHead {
                    status,
                    request_id: Some("req-1".to_owned()),
                    retry_count: 2,
                    headers: {
                        let mut headers = norte_types::Headers::new();
                        headers.append("retry-after", "7")?;
                        headers
                    },
                },
                body,
            })
        })
    }
}

fn profile() -> norte_core::Result<VendorProfile> {
    VendorProfile::builder()
        .provider(norte_core::ProviderId::new("acme")?)
        .wire(norte_core::WireFamily::new("acme.wire")?)
        .base_url("https://api.example.com/v1")
        .build()
}

#[tokio::test]
async fn a_host_transport_is_enough_to_send_a_json_call() -> norte_core::Result<()> {
    let transport = Arc::new(Recorded::new(200, vec![r#"{"ok": "#, "true}"]));
    let client = PortedClient::new(transport.clone());

    let answer = client
        .send_json(HttpRequest::post_json(
            &profile().expect("profile"),
            "chat",
            &json!({ "a": 1 }),
        )?)
        .await
        .expect("answer");

    assert_eq!(answer, json!({ "ok": true }), "the chunks are one body");
    Ok(())
}

#[tokio::test]
async fn a_host_transport_is_enough_to_decode_an_sse_stream() -> norte_core::Result<()> {
    use futures_util::StreamExt;

    let transport = Arc::new(Recorded::new(200, vec!["data: one\n\ndata: two\n", "\n"]));
    let client = PortedClient::new(transport);

    let stream = client
        .send_sse(HttpRequest::post_json(
            &profile().expect("profile"),
            "stream",
            &json!({}),
        )?)
        .await
        .expect("stream");
    let events: Vec<_> = stream
        .map(|event| event.expect("event"))
        .collect::<Vec<_>>()
        .await;

    assert_eq!(events.len(), 2);
    assert_eq!(events[0].data, "one");
    assert_eq!(events[1].data, "two");
    assert_eq!(events[0].request_id.as_deref(), Some("req-1"));
    assert_eq!(events[0].response_status, Some(200));
    Ok(())
}

/// The media type of the body is a header of the request that is sent, not
/// only a field of the body: the preparation settles it, so every transport
/// writes it without deciding it again.
#[test]
fn a_json_body_prepares_its_content_type() -> norte_core::Result<()> {
    let prepared = norte_http::prepared::Prepared::new(HttpRequest::post_json(
        &profile().expect("profile"),
        "chat",
        &json!({ "a": 1 }),
    )?)?;

    assert_eq!(
        prepared.headers.get("content-type"),
        Some("application/json")
    );
    assert_eq!(
        prepared.headers.get("content-length"),
        Some("7".to_owned()).as_deref(),
        "the length is the body's, settled once"
    );
    Ok(())
}

#[tokio::test]
async fn a_json_error_document_is_not_a_successful_result() -> Result<()> {
    for status in [400, 401, 404, 405, 429, 500] {
        let client = PortedClient::new(Arc::new(Recorded::new(
            status,
            vec![r#"{"error":{"message":"denied"}}"#],
        )));
        let error = client
            .send_json(HttpRequest::post_json(&profile()?, "chat", &json!({}))?)
            .await
            .expect_err("HTTP failure");
        let Error::Provider(provider) = error else {
            panic!("expected provider error")
        };
        assert_eq!(provider.status, Some(status));
        assert_eq!(provider.message, "denied");
        assert_eq!(provider.transport_retries, 2);
        assert_eq!(
            provider.retry_after,
            Some(std::time::Duration::from_secs(7))
        );
        assert_eq!(provider.extensions.get("request_id"), Some(&json!("req-1")));
    }
    Ok(())
}
