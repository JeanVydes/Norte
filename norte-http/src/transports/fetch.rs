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

use js_sys::Reflect;
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortController, Request, Response};

use crate::port::{HttpHead, HttpRequest, HttpResponse, HttpTransport, TransportFuture};

mod helpers;
mod request;

use helpers::{js, stream_of};
use request::request_with;

use crate::port::REQUEST_ID_HEADERS;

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
    pub fn request(&self, request: HttpRequest) -> Result<Request> {
        request_with(request, None)
    }
}

impl HttpTransport for FetchTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        let transport = *self;
        // The `JavaScript` objects never leave this thread and never cross the
        // future's boundary: the fetch runs in a local task and the future only
        // awaits a channel, which is `Send`.
        Box::pin(async move {
            // Nothing is sent before this future is polled: a request dropped
            // unwatched never reaches the network.
            if request.timeout.is_some() {
                return Err(Error::InvalidInput("Fetch does not support a response-head timeout; cancel the pending request from the host".to_owned()));
            }
            let (mut sender, receiver) = tokio::sync::oneshot::channel();
            wasm_bindgen_futures::spawn_local(async move {
                if sender.is_closed() {
                    return;
                }
                let controller = match AbortController::new().map_err(js) {
                    Ok(controller) => controller,
                    Err(error) => {
                        let _ = sender.send(Err(error));
                        return;
                    }
                };
                let send = async {
                    let request = request_with(request, Some(&controller.signal()))?;
                    transport.send_now(request).await
                };
                tokio::select! {
                    biased;
                    () = sender.closed() => controller.abort(),
                    answer = send => { let _ = sender.send(answer); }
                }
            });
            receiver.await.map_err(|_| {
                Error::provider(ProviderError::new(
                    ProviderErrorKind::Transport,
                    "the fetch task ended without an answer",
                ))
            })?
        })
    }
}

impl FetchTransport {
    /// Sends an already built browser request, answering with the port's
    /// response.
    async fn send_now(&self, request: Request) -> Result<HttpResponse> {
        let response = fetch(&request).await?;
        let status = response.status();
        let request_id = REQUEST_ID_HEADERS
            .iter()
            .find_map(|name| response.headers().get(name).ok().flatten());
        // Every status is an answer: the head and the body go to the caller,
        // which decides what the status means. Only the fetch failing is an
        // error, and `fetch` already returned it.
        let body = match response.body() {
            // A response with no body is a valid one (`204`, `304`): the caller
            // gets an empty stream rather than an error.
            None => Box::pin(futures_util::stream::empty()) as crate::port::BodyStream,
            Some(body) => Box::pin(stream_of(body)),
        };
        Ok(HttpResponse {
            head: HttpHead {
                status,
                request_id,
                retry_count: 0,
                headers: headers_of(&response),
            },
            body,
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
