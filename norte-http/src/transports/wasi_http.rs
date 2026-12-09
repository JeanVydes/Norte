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
    Body, HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport, TransportFuture,
};

mod body;

use body::{read_all, read_incoming, transport, write_body};

/// The headers a provider names its request with, in the order they are tried.
const REQUEST_ID_HEADERS: [&str; 3] = ["x-request-id", "request-id", "x-goog-request-id"];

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
        let mut url = request.url.clone();
        if let Some((name, value)) = request.auth.query_param() {
            url.query_pairs_mut().append_pair(name, value);
        }
        let options = types::RequestOptions::new();
        if let Some(timeout) = request.timeout {
            let nanos = u64::try_from(timeout.as_nanos()).unwrap_or(u64::MAX);
            let _ = options.set_first_byte_timeout(Some(nanos));
        }
        let fields = types::Fields::new();
        let headers = request
            .auth
            .headers()?
            .into_iter()
            .map(|(name, value)| {
                let value = value.to_str().unwrap_or_default().as_bytes().to_vec();
                (name.to_string(), value)
            })
            .chain(request.default_headers.iter().flat_map(|(name, values)| {
                values
                    .iter()
                    .map(move |value| (name.as_str().to_owned(), value.as_bytes().to_vec()))
            }))
            // The accept and content-type of the request itself are headers
            // too: a provider that gets a JSON body without its content type
            // rejects a request that was serialized correctly.
            .chain(std::iter::once((
                "accept".to_owned(),
                request.accept.as_bytes().to_vec(),
            )))
            .chain(match &request.body {
                Body::Bytes { content_type, .. } | Body::Stream { content_type, .. } => {
                    Some(("content-type".to_owned(), content_type.as_bytes().to_vec()))
                }
                Body::Empty | Body::Multipart(_) => None,
            })
            // Operation headers last, before authentication: they describe this
            // request, and the signature covers them.
            .chain(request.headers.iter().flat_map(|(name, values)| {
                values
                    .iter()
                    .map(move |value| (name.as_str().to_owned(), value.as_bytes().to_vec()))
            }));
        let mut headers: Vec<(String, Vec<u8>)> = headers.collect();
        // Authentication that covers the whole request is applied last, once
        // the method, the URL and the headers are final.
        let body_bytes = match &request.body {
            Body::Bytes { bytes, .. } => bytes.as_ref(),
            Body::Empty | Body::Multipart(_) | Body::Stream { .. } => &[],
        };
        let outgoing = crate::aws::Outgoing {
            method: match request.method {
                HttpMethod::Get => "GET",
                HttpMethod::Post => "POST",
                HttpMethod::Put => "PUT",
                HttpMethod::Patch => "PATCH",
                HttpMethod::Delete => "DELETE",
            },
            url: &url,
            headers: headers
                .iter()
                .map(|(name, value)| {
                    (
                        name.to_lowercase(),
                        String::from_utf8_lossy(value).into_owned(),
                    )
                })
                .collect(),
            body: body_bytes,
        };
        for (name, value) in crate::aws::apply_auth(
            &request.auth,
            &request.default_headers,
            &outgoing,
            chrono::Utc::now(),
        )? {
            headers.push((name, value.into_bytes()));
        }
        for (name, value) in headers {
            fields
                .append(&name, &value)
                .map_err(|error| transport(&format!("the host refused a header: {error:?}")))?;
        }
        let outgoing = OutgoingRequest::new(fields);
        outgoing
            .set_method(&method(request.method))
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
        write_body(&body, &request.body)?;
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
        let retry_after = headers
            .get("retry-after")
            .first()
            .and_then(|value| String::from_utf8(value.clone()).ok())
            .and_then(|value| value.parse::<u64>().ok())
            .map(std::time::Duration::from_secs);
        let incoming = response
            .consume()
            .map_err(|()| transport("the host refused to consume the response"))?;
        let head = HttpHead {
            status,
            request_id,
            retry_count: 0,
            headers: headers_of(&headers),
        };
        if !head.is_success() {
            // An error status is an answer, not a transport failure: its body
            // carries the vendor's message, and it is read before the error is
            // built, so the caller sees what the provider said.
            let bytes = read_all(incoming).await.unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            return Err(crate::status::status_error(status, &text, retry_after));
        }
        Ok(HttpResponse {
            head,
            body: Box::pin(read_incoming(incoming)),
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

fn method(method: HttpMethod) -> Method {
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
