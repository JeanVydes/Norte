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

use norte_http::port::{Body, HttpMethod, HttpRequest};
use norte_http::{AuthScheme, Endpoint, VendorProfile};

fn profile() -> VendorProfile {
    VendorProfile::builder()
        .provider("acme")
        .wire("acme.wire")
        .base_url("https://api.example.com:8443/v1")
        .endpoint(Endpoint::Inference, "events")
        .build()
        .expect("profile")
}

#[test]
fn a_request_keeps_its_port_its_query_and_its_body_type() {
    let profile = profile();
    let mut url = profile.endpoint("events").expect("endpoint");
    url.query_pairs_mut().append_pair("alt", "sse");

    assert_eq!(url.host_str(), Some("api.example.com"));
    assert_eq!(url.port(), Some(8443), "a non-default port is preserved");
    assert_eq!(url.path(), "/v1/events");
    assert_eq!(url.query(), Some("alt=sse"));

    let request =
        HttpRequest::post_json(&profile, "events", &serde_json::json!({})).expect("request");
    assert_eq!(request.method, HttpMethod::Post);
    match request.body {
        Body::Bytes { content_type, .. } => assert_eq!(content_type, "application/json"),
        _ => panic!("a JSON request carries bytes"),
    }
}

#[test]
fn a_wasi_request_preserves_each_supported_http_method() {
    for method in [
        HttpMethod::Get,
        HttpMethod::Post,
        HttpMethod::Put,
        HttpMethod::Patch,
        HttpMethod::Delete,
    ] {
        let request = HttpRequest::on(&profile(), method, "events").expect("request");
        assert_eq!(request.method, method);
        assert_eq!(request.url().path(), "/v1/events");
    }
}

#[test]
fn a_wasi_request_preserves_synthetic_bearer_auth_as_a_header() {
    let profile = profile()
        .into_builder()
        .auth(AuthScheme::bearer("synthetic-token"))
        .build()
        .expect("authenticated profile");
    let request =
        HttpRequest::post_json(&profile, "events", &serde_json::json!({})).expect("request");
    let prepared = norte_http::prepared::Prepared::new(request).expect("prepared request");
    assert_eq!(
        prepared.headers.get("authorization"),
        Some("Bearer synthetic-token")
    );
}
