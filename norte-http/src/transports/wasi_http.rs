//! The `WASI` preview 2 transport, over `wasi:http`.
//!
//! A `WASI` host owns the sockets and the network policy: the component asks
//! `wasi:http/outgoing-handler` for a response and the host decides whether it
//! may be made at all. Nothing here is JavaScript, and no browser type is
//! involved.
//!
//! The host also owns the async: `wasi:io/poll` gives a [`Pollable`] per
//! resource, and there is no Rust future behind it. This transport therefore
//! waits with `Pollable::block`, which parks the component's thread on the host
//! until the resource is ready. That is the documented limitation: on a
//! single-threaded executor the wait is inside the call, so a host that needs
//! concurrency has to give the component its own thread per call.

use norte_core::Result;
use wasip2::http::types::{Method, OutgoingBody, OutgoingRequest, Scheme};
use wasip2::http::{outgoing_handler, types};

use crate::port::{
    HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport, TransportFuture,
};
use crate::prepared::Prepared;

mod body;

use body::{read_incoming, transport, write_body};

use crate::port::REQUEST_ID_HEADERS;

/// The `WASI` preview 2 transport: one `wasi:http` request per call.
#[derive(Clone, Copy, Debug, Default)]
pub struct WasiHttpTransport;

impl WasiHttpTransport {
    /// A transport that sends through the host's `wasi:http`.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// Sends one request and waits for its response head.
    ///
    /// # Errors
    ///
    /// Returns a transport error when the host refuses the request, and a
    /// capability error for a multipart body, which this port has no boundary
    /// to assemble.
    pub async fn send_blocking(&self, request: HttpRequest) -> Result<HttpResponse> {
        let timeout = request.timeout;
        let method = request.method;
        let prepared = Prepared::new(request)?;
        if matches!(
            prepared.body,
            crate::prepared::PreparedBody::Multipart(_)
                | crate::prepared::PreparedBody::Stream { .. }
        ) {
            return Err(norte_core::Error::InvalidInput(
                "WASI HTTP supports only empty and buffered request bodies".to_owned(),
            ));
        }
        let url = prepared.url.clone();
        let options = types::RequestOptions::new();
        if let Some(timeout) = timeout {
            let nanos = u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX);
            options
                .set_first_byte_timeout(Some(nanos))
                .map_err(|()| transport("the host refused the first-byte timeout"))?;
        }
        let fields = types::Fields::new();
        // Every header the preparation decided, once: authentication is already
        // among them, so it is not added a second time here.
        for (name, value) in prepared.header_pairs() {
            // wasi:http sets the Host header from the outgoing authority.
            if name == "host" {
                continue;
            }
            fields
                .append(&name, value.as_bytes())
                .map_err(|error| transport(&format!("the host refused a header: {error:?}")))?;
        }
        let outgoing = OutgoingRequest::new(fields);
        outgoing
            .set_method(&method_of(method))
            .map_err(|()| transport("the host refused the method"))?;
        outgoing
            .set_scheme(Some(&scheme(&url)))
            .map_err(|()| transport("the host refused the scheme"))?;
        outgoing
            .set_authority(Some(&authority(&url)))
            .map_err(|()| transport("the host refused the authority"))?;
        let mut path = url.path().to_owned();
        if let Some(query) = url.query() {
            path.push('?');
            path.push_str(query);
        }
        outgoing
            .set_path_with_query(Some(&path))
            .map_err(|()| transport("the host refused the path"))?;

        // The body resource is taken before the request is handed to the host:
        // after the transfer it is no longer ours to ask.
        let body = outgoing
            .body()
            .map_err(|()| transport("the host refused a body"))?;
        let pending = outgoing_handler::handle(outgoing, Some(options))
            .map_err(|code| transport(&format!("the request was refused: {code:?}")))?;
        write_body(&body, prepared.body)?;
        OutgoingBody::finish(body, None)
            .map_err(|code| transport(&format!("the body was refused: {code:?}")))?;

        let pollable = pending.subscribe();
        pollable.block();
        drop(pollable);

        let response = match pending.get() {
            None => return Err(transport("the response is not ready after the wait")),
            Some(Err(())) => return Err(transport("the response was already taken")),
            Some(Ok(Err(code))) => {
                return Err(transport(&format!("the request failed: {code:?}")));
            }
            Some(Ok(Ok(response))) => response,
        };
        let status = response.status();
        let headers = response.headers();
        let request_id = REQUEST_ID_HEADERS.iter().find_map(|name| {
            headers
                .get(name)
                .first()
                .and_then(|value| String::from_utf8(value.clone()).ok())
                .filter(|value| !value.is_empty())
        });
        let incoming = response
            .consume()
            .map_err(|()| transport("the host refused to consume the response"))?;
        // Every status is an answer: the head and the body go to the caller,
        // which decides what the status means.
        Ok(HttpResponse {
            head: HttpHead {
                status,
                request_id,
                retry_count: 0,
                headers: headers_of(&headers),
            },
            body: Box::pin(read_incoming(incoming)?),
        })
    }
}

impl HttpTransport for WasiHttpTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        // The wait parks the thread, but the response is a plain value and the
        // body is a boxed `Send` stream, so the future carries nothing the
        // runtime cannot move.
        let transport = *self;
        Box::pin(async move { transport.send_blocking(request).await })
    }
}

fn method_of(method: HttpMethod) -> Method {
    match method {
        HttpMethod::Get => Method::Get,
        HttpMethod::Post => Method::Post,
        HttpMethod::Put => Method::Put,
        HttpMethod::Patch => Method::Patch,
        HttpMethod::Delete => Method::Delete,
    }
}

fn authority(url: &url::Url) -> String {
    match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_owned(),
    }
}

fn scheme(url: &url::Url) -> Scheme {
    if url.scheme() == "http" {
        Scheme::Http
    } else {
        Scheme::Https
    }
}

/// Every response header as the neutral type.
///
/// A header whose name or value is not representable is skipped rather than
/// failing the response: the head is still a usable answer without it.
fn headers_of(headers: &types::Fields) -> norte_types::Headers {
    let mut out = norte_types::Headers::new();
    for (name, value) in headers.entries() {
        // `entries` flattens the repeats: one pair per value, in order.
        if let Ok(value) = String::from_utf8(value) {
            let _ = out.append(name, value);
        }
    }
    out
}
