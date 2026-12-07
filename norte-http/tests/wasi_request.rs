//! The `WASI` transport's request shape, pinned without a `WASI` host.
//!
//! The transport itself needs `wasi:http`, which only a host provides, so this
//! case pins the part that is ours: the headers a request turns into, the
//! authority of a URL with a port, and the path with its query. They are the
//! values the earlier review found missing.

#![cfg(all(
    target_arch = "wasm32",
    target_os = "wasi",
    target_env = "p2",
    feature = "wasi-http"
))]

use wasm_bindgen_test::wasm_bindgen_test;

use norte_core::{ProviderId, WireFamily};
use norte_http::port::{Body, HttpMethod, HttpRequest};
use norte_http::{Endpoint, VendorProfile};

fn profile() -> VendorProfile {
    VendorProfile::new(
        ProviderId::new("acme").expect("provider"),
        WireFamily::new("acme.wire").expect("wire"),
        "https://api.example.com:8443/v1",
    )
    .expect("profile")
    .with_endpoint(Endpoint::Inference, "events")
}

#[wasm_bindgen_test]
fn a_request_keeps_its_port_its_query_and_its_body_type() {
    let profile = profile();
    let mut url = profile.endpoint("events").expect("endpoint");
    url.query_pairs_mut().append_pair("alt", "sse");

    assert_eq!(url.host_str(), Some("api.example.com"));
    assert_eq!(url.port(), Some(8443), "a non-default port is preserved");
    assert_eq!(url.path(), "/v1/events");
    assert_eq!(url.query(), Some("alt=sse"));

    let request = HttpRequest::post_json(&profile, "events", &serde_json::json!({}));
    assert_eq!(request.method, HttpMethod::Post);
    match request.body {
        Body::Bytes { content_type, .. } => assert_eq!(content_type, "application/json"),
        other => panic!("a JSON request carries bytes, got {other:?}"),
    }
}
