//! The browser transport, in a real browser.
//!
//! `wasm-bindgen-test` runs this inside a browser, so `fetch`, `Response` and
//! `ReadableStream` are the real ones. The request goes to the page's own origin
//! through a data URL, which needs no server, and the response is read back
//! through the transport's streaming path.

#![cfg(target_family = "wasm")]

use futures_util::StreamExt;
use wasm_bindgen_test::wasm_bindgen_test;

use norte_core::{ProviderId, WireFamily};
use norte_http::port::{HttpRequest, HttpTransport};
use norte_http::transports::fetch::FetchTransport;
use norte_http::{Endpoint, VendorProfile};

/// The transport, pointed at a data URL: no network, no CORS, a real `fetch`.
fn request() -> HttpRequest {
    let profile = VendorProfile::new(
        ProviderId::new("acme").expect("provider"),
        WireFamily::new("acme.wire").expect("wire"),
        "data:text/plain,",
    )
    .expect("profile")
    .with_endpoint(Endpoint::Inference, &"hello%20from%20fetch".repeat(200));
    HttpRequest {
        accept: "text/plain".to_owned(),
        ..HttpRequest::post_json(&profile, "ignored", &serde_json::json!({}))
    }
}

#[wasm_bindgen_test]
async fn a_browser_fetch_streams_its_body() {
    let response = FetchTransport::new().send(request()).await.expect("fetch");

    assert_eq!(response.head.status, 200);
    let chunks: Vec<bytes::Bytes> = response
        .body
        .map(|chunk| chunk.expect("chunk"))
        .collect()
        .await;
    let body: Vec<u8> = chunks.concat();
    assert!(
        !body.is_empty(),
        "the data URL's body arrived through the stream"
    );
}
