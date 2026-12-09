//! The browser transport, over the `Fetch` API.
//!
//! A browser owns the sockets, the `TLS`, the DNS and the `HTTP` versions; a
//! wasm module only gets `fetch`, and the request and the response are
//! `JavaScript` objects. That is why this file is full of `web_sys` types and
//! the rest of the crate never sees one.
//!
//! Two things the browser decides and this transport cannot: `CORS`, which the
//! provider has to allow for the page's origin, and the headers it refuses to
//! let a page set. A key shipped in a public page is readable by anyone who
//! loads it, so a browser host normally proxies through its own server.

use js_sys::{Reflect, Uint8Array};
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortController, AbortSignal, Headers, Request, RequestInit, Response};

use crate::port::{Body, HttpHead, HttpRequest, HttpResponse, HttpTransport, TransportFuture};

mod helpers;
mod reader;

use helpers::{js, method, stream_of};
use reader::read_text;

/// The headers a provider names its request with, in the order they are tried.
const REQUEST_ID_HEADERS: [&str; 3] = ["x-request-id", "request-id", "x-goog-request-id"];

/// The host header value of `url`: the authority, port included when it has one.
fn host_of(url: &url::Url) -> String {
    match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or_default()),
        None => url.host_str().unwrap_or_default().to_owned(),
    }
}

/// The browser transport: one `fetch` per request.
#[derive(Clone, Copy, Debug, Default)]
pub struct FetchTransport;

impl FetchTransport {
    /// A transport that sends through the host's `fetch`.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// The `fetch` request for one port request.
    ///
    /// The request body is buffered: a browser only streams one with
    /// `duplex: "half"`, which needs an origin trial, and a provider request is
    /// a small `JSON` document anyway. The response is not buffered: it is read
    /// as a stream, so `SSE` keeps arriving as it is produced.
    ///
    /// # Errors
    ///
    /// Returns an input error when the path cannot be joined onto the base
    /// `URL`, when the browser refuses a header, and a capability error for a
    /// multipart body, whose boundary only the browser may set.
    pub fn request(&self, request: &HttpRequest) -> Result<Request> {
        self.request_with(request, None)
    }

    /// The `fetch` request for one port request, carrying `signal` so the host
    /// can abort it.
    ///
    /// # Errors
    ///
    /// Returns an input error when the path cannot be joined onto the base
    /// `URL`, when the browser refuses a header, and a capability error for a
    /// multipart body, whose boundary only the browser may set.
    fn request_with(&self, request: &HttpRequest, signal: Option<&AbortSignal>) -> Result<Request> {
        let mut url = request.url()?;
        if let Some((name, value)) = request.profile.auth.query_param() {
            url.query_pairs_mut().append_pair(name, value);
        }
        let init = RequestInit::new();
        init.set_method(method(request.method));
        let headers = Headers::new().map_err(js)?;
        headers.set("accept", &request.accept).map_err(js)?;
        for (name, value) in request.profile.auth.headers()? {
            let value = value.to_str().unwrap_or_default();
            headers.set(name.as_str(), value).map_err(js)?;
        }
        for (name, value) in &request.profile.headers {
            headers.set(name, value).map_err(js)?;
        }
        // Operation headers come after the profile's: they describe this
        // request, and authentication is applied last over both.
        for (name, values) in request.headers.iter() {
            for value in values {
                headers.set(name.as_str(), value).map_err(js)?;
            }
        }
        init.set_headers(&headers);
        if let Some(signal) = signal {
            init.set_signal(Some(signal));
        }
        match &request.body {
            Body::Empty => {}
            Body::Bytes {
                content_type,
                bytes,
            } => {
                headers.set("content-type", content_type).map_err(js)?;
                init.set_body(&Uint8Array::from(bytes.as_ref()));
            }
            Body::Multipart(_) => {
                return Err(Error::InvalidInput(
                    "a multipart body through fetch: the browser sets the boundary".to_owned(),
                ));
            }
            Body::Stream { .. } => {
                // `fetch` only takes a streaming request body with
                // `duplex: "half"`, which needs an origin trial: rather than
                // buffer the whole file to hide that, the port refuses it.
                return Err(Error::Unsupported {
                    what: "a streamed request body through fetch".to_owned(),
                    provider: request.profile.provider.clone(),
                });
            }
        }
        // Authentication that covers the whole request is applied last, once
        // the method, the URL and the headers are final: a signature computed
        // before the body or a header was set would cover another request.
        let body = match &request.body {
            Body::Bytes { bytes, .. } => bytes.as_ref(),
            Body::Empty | Body::Multipart(_) | Body::Stream { .. } => &[],
        };
        let mut sent: Vec<(String, String)> = vec![
            ("accept".to_owned(), request.accept.clone()),
            ("host".to_owned(), host_of(&url)),
        ];
        sent.extend(
            request
                .profile
                .headers
                .iter()
                .map(|(name, value)| (name.to_lowercase(), value.clone())),
        );
        if let Body::Bytes { content_type, .. } | Body::Stream { content_type, .. } = &request.body
        {
            sent.push(("content-type".to_owned(), content_type.clone()));
        }
        let outgoing = crate::aws::Outgoing {
            method: method(request.method),
            url: &url,
            headers: sent,
            body,
        };
        for (name, value) in
            crate::aws::apply_auth(&request.profile, &outgoing, chrono::Utc::now())?
        {
            headers.set(&name, &value).map_err(js)?;
        }
        Request::new_with_str_and_init(url.as_str(), &init).map_err(js)
    }
}

impl HttpTransport for FetchTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        // The `JavaScript` objects never leave this thread and never cross the
        // future's boundary: the fetch runs in a local task and the future only
        // awaits a channel, which is `Send`.
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let transport = *self;
        let controller = AbortController::new().ok();
        let signal = controller.as_ref().map(AbortController::signal);
        wasm_bindgen_futures::spawn_local(async move {
            let _ = sender.send(transport.send_now(request, signal).await);
        });
        Box::pin(async move {
            // Dropping the future drops this guard, which aborts the request: a
            // caller that gives up on the answer gives up on the network.
            let _abort = Abort(controller);
            receiver.await.unwrap_or_else(|_| {
                Err(Error::provider(ProviderError::new(
                    ProviderErrorKind::Transport,
                    "the fetch task ended without an answer",
                )))
            })
        })
    }
}

/// Aborts its request when it is dropped.
struct Abort(Option<AbortController>);

impl Drop for Abort {
    fn drop(&mut self) {
        if let Some(controller) = &self.0 {
            controller.abort();
        }
    }
}

impl FetchTransport {
    async fn send_now(
        &self,
        request: HttpRequest,
        signal: Option<AbortSignal>,
    ) -> Result<HttpResponse> {
        let request = self.request_with(&request, signal.as_ref())?;
        let response = fetch(&request).await?;
        let status = response.status();
        let request_id = REQUEST_ID_HEADERS
            .iter()
            .find_map(|name| response.headers().get(name).ok().flatten());
        if !(200..300).contains(&status) {
            // The error body is read under the same cap as a successful one:
            // a broken server cannot make the page buffer without end.
            let (text, complete) = match response.body() {
                Some(body) => read_text(body).await,
                None => (String::new(), true),
            };
            let text = if complete {
                text
            } else {
                format!("{text} [the error body was cut short]")
            };
            let retry_after = response
                .headers()
                .get("retry-after")
                .ok()
                .flatten()
                .and_then(|value| value.parse::<u64>().ok())
                .map(std::time::Duration::from_secs);
            return Err(crate::status::status_error(status, &text, retry_after));
        }
        let body = response.body().ok_or_else(|| {
            Error::provider(ProviderError::new(
                ProviderErrorKind::Transport,
                "the response carries no body stream",
            ))
        })?;
        Ok(HttpResponse {
            head: HttpHead {
                status,
                request_id,
                retry_count: 0,
                headers: headers_of(&response),
            },
            body: Box::pin(stream_of(body)),
        })
    }
}

/// Every response header as the neutral type.
///
/// The browser decides which headers a page may read: one it withholds for
/// `CORS` is simply absent here, which is why an absent header is not proof the
/// server did not send it. A header whose value the browser refuses to expose
/// is skipped rather than failing the response.
fn headers_of(response: &Response) -> norte_types::Headers {
    let headers = response.headers();
    let names = headers.keys();
    let mut out = norte_types::Headers::new();
    for name in names {
        // `keys` yields the names as `JsValue`s: a `Result`, which the browser
        // fills for every header it lets the page see.
        let Ok(name) = name else { continue };
        let Some(name) = name.as_string() else {
            continue;
        };
        if let Ok(Some(value)) = headers.get(&name) {
            let _ = out.append(name, value);
        }
    }
    out
}

/// Sends a request with whichever `fetch` the host has.
///
/// A browser page has `window`, a worker has a global scope, and any other
/// `JavaScript` host exposes `fetch` on its global object; all three are tried,
/// in that order, so the transport does not assume a page.
async fn fetch(request: &Request) -> Result<Response> {
    let promise: js_sys::Promise = if let Some(window) = web_sys::window() {
        window.fetch_with_request(request)
    } else if let Ok(worker) = js_sys::global().dyn_into::<web_sys::WorkerGlobalScope>() {
        worker.fetch_with_request(request)
    } else {
        let global = js_sys::global();
        let fetch = Reflect::get(&global, &JsValue::from_str("fetch")).map_err(js)?;
        let fetch: js_sys::Function = fetch.dyn_into().map_err(js)?;
        fetch
            .call1(&global, request)
            .map_err(js)?
            .dyn_into()
            .map_err(js)?
    };
    let response = JsFuture::from(promise).await.map_err(js)?;
    response.dyn_into().map_err(js)
}
