//! Turning a port request into a browser `Request`: its headers, its body, and
//! the authentication that has to be computed over the final shape.
//!
//! It is split from the transport because it is the part that decides what goes
//! on the wire, and it is the part a host reads when it asks why a header was
//! refused.

use js_sys::Uint8Array;
use norte_core::{Error, Result};
use web_sys::{AbortSignal, Headers, Request, RequestInit};

use super::helpers::{js, method};
use crate::port::{Body, HttpRequest};

/// The `fetch` request for one port request, carrying `signal` so the host can
/// abort it.
///
/// # Errors
///
/// Returns an input error when a body cannot be sent as it is (a multipart
/// boundary is the browser's, and a streamed body needs `duplex`), and when the
/// browser refuses a header.
pub(super) fn request_with(request: &HttpRequest, signal: Option<&AbortSignal>) -> Result<Request> {
    let mut url = request.url.clone();
    if let Some((name, value)) = request.auth.query_param() {
        url.query_pairs_mut().append_pair(name, value);
    }
    let init = RequestInit::new();
    init.set_method(method(request.method));
    let headers = Headers::new().map_err(js)?;
    headers.set("accept", &request.accept).map_err(js)?;
    for (name, value) in request.auth.headers()? {
        let value = value.to_str().unwrap_or_default();
        headers.set(name.as_str(), value).map_err(js)?;
    }
    // Configured headers first, then the operation's: they describe this
    // request, and authentication is applied last over both.
    for (name, values) in request.default_headers.iter() {
        for value in values {
            headers.set(name.as_str(), value).map_err(js)?;
        }
    }
    for (name, values) in request.headers.iter() {
        for value in values {
            headers.set(name.as_str(), value).map_err(js)?;
        }
    }
    init.set_headers(&headers);
    if let Some(signal) = signal {
        init.set_signal(Some(signal));
    }
    let body = match &request.body {
        Body::Empty => &[],
        Body::Bytes {
            content_type,
            bytes,
        } => {
            headers.set("content-type", content_type).map_err(js)?;
            init.set_body(&Uint8Array::from(bytes.as_ref()));
            bytes.as_ref()
        }
        Body::Multipart(_) => {
            return Err(Error::InvalidInput(
                "a multipart body through fetch: the browser sets the boundary".to_owned(),
            ));
        }
        Body::Stream { .. } => {
            // `fetch` only takes a streaming request body with
            // `duplex: "half"`, which needs an origin trial: rather than buffer
            // the whole file to hide that, the port refuses it.
            return Err(Error::InvalidInput(
                "a streamed request body through fetch: the browser needs duplex support"
                    .to_owned(),
            ));
        }
    };
    // Authentication that covers the whole request is applied last, once the
    // method, the URL and the headers are final: a signature computed before
    // the body or a header was set would cover another request.
    let mut sent: Vec<(String, String)> = vec![("accept".to_owned(), request.accept.clone())];
    sent.extend(request.default_headers.iter().flat_map(|(name, values)| {
        values
            .iter()
            .map(move |value| (name.as_str().to_owned(), value.clone()))
    }));
    sent.extend(request.headers.iter().flat_map(|(name, values)| {
        values
            .iter()
            .map(move |value| (name.as_str().to_owned(), value.clone()))
    }));
    if let Body::Bytes { content_type, .. } = &request.body {
        sent.push(("content-type".to_owned(), content_type.clone()));
    }
    let outgoing = crate::aws::Outgoing {
        method: method(request.method),
        url: &url,
        headers: sent,
        body,
    };
    for (name, value) in crate::aws::apply_auth(
        &request.auth,
        &request.default_headers,
        &outgoing,
        chrono::Utc::now(),
    )? {
        headers.set(&name, &value).map_err(js)?;
    }
    Request::new_with_str_and_init(url.as_str(), &init).map_err(js)
}
