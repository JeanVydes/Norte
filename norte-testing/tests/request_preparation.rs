//! Request preparation: header precedence, and a request that cannot be built
//! never reaching the network.

#![cfg(not(target_family = "wasm"))]

use norte_core::{ProviderId, Result, WireFamily};
use norte_http::port::{Body, HttpMethod, HttpRequest, MultipartField};
use norte_http::prepared::Prepared;
use norte_http::transports::native::NativeTransport;
use norte_http::{AuthScheme, HttpTransport, VendorProfile};

fn profile() -> Result<VendorProfile> {
    VendorProfile::builder()
        .provider(ProviderId::new("acme")?)
        .wire(WireFamily::new("acme.wire")?)
        .base_url("https://api.example.test/v1")
        .build()
}

/// Every value of `name` in a prepared request.
fn values(prepared: &Prepared, name: &str) -> Vec<String> {
    prepared.headers.get_all(name).to_vec()
}

#[test]
fn the_operation_replaces_a_single_valued_header() -> Result<()> {
    let mut request = HttpRequest::on(&profile()?, HttpMethod::Get, "models")?;
    request
        .default_headers
        .append("authorization", "Bearer stale")?;
    request.headers.append("authorization", "Bearer fresh")?;

    let prepared = Prepared::new(request)?;
    assert_eq!(values(&prepared, "authorization"), vec!["Bearer fresh"]);
    Ok(())
}

#[test]
fn a_list_valued_header_keeps_every_value() -> Result<()> {
    let mut request = HttpRequest::on(&profile()?, HttpMethod::Get, "models")?;
    request.default_headers.append("cookie", "a=1")?;
    request.headers.append("cookie", "b=2")?;

    let prepared = Prepared::new(request)?;
    assert_eq!(values(&prepared, "cookie"), vec!["a=1", "b=2"]);
    Ok(())
}

#[test]
fn authentication_is_the_last_word_on_its_own_header() -> Result<()> {
    let profile = profile()?
        .into_builder()
        .auth(AuthScheme::bearer("sk-real"))
        .build()?;
    let mut request = HttpRequest::on(&profile, HttpMethod::Get, "models")?;
    request
        .default_headers
        .append("authorization", "Bearer stale")?;

    let prepared = Prepared::new(request)?;
    let authorization = values(&prepared, "authorization");
    assert_eq!(authorization.len(), 1, "{authorization:?}");
    assert_eq!(authorization[0], "Bearer sk-real");
    Ok(())
}

#[test]
fn the_host_and_the_accept_of_the_request_replace_stale_ones() -> Result<()> {
    let mut request = HttpRequest::on(&profile()?, HttpMethod::Get, "models")?;
    request.default_headers.append("host", "wrong.example")?;
    request.accept = "text/event-stream".to_owned();

    let prepared = Prepared::new(request)?;
    assert_eq!(values(&prepared, "host"), vec!["api.example.test"]);
    assert_eq!(values(&prepared, "accept"), vec!["text/event-stream"]);
    Ok(())
}

/// A multipart field whose media type is invalid cannot be sent, so nothing is:
/// the error is returned and the server receives no request at all.
#[tokio::test]
async fn an_unbuildable_multipart_sends_nothing() {
    let server = norte_testing::files_server::Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider(ProviderId::new("openai").expect("provider"))
        .wire(WireFamily::new("openai.chat").expect("wire"))
        .base_url(&server.base)
        .build()
        .expect("profile");
    let transport = NativeTransport::new().expect("transport");
    // A media type with a parameter the multipart encoder cannot express is
    // what makes the form fail: the field is built before anything is sent.
    let mut request = HttpRequest::on(&profile, HttpMethod::Post, "files").expect("request");
    request.body = Body::Multipart(vec![MultipartField::File {
        name: "file".to_owned(),
        filename: "a.bin".to_owned(),
        mime: "not a mime type".to_owned(),
        bytes: b"data".to_vec(),
    }]);

    let result = transport.send(request).await;
    assert!(result.is_err(), "the request cannot be built");
    assert_eq!(server.recorded().len(), 0, "nothing reached the network");
}
