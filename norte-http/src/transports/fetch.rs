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
use web_sys::{AbortController, AbortSignal, Request, Response};

use crate::port::{HttpHead, HttpRequest, HttpResponse, HttpTransport, TransportFuture};

mod helpers;
mod reader;
mod request;

use helpers::{js, stream_of};
use reader::read_text;
use request::request_with;

/// The headers a provider names its request with, in the order they are tried.
const REQUEST_ID_HEADERS: [&str; 3] = ["x-request-id", "request-id", "x-goog-request-id"];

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
            // The guard aborts the request while it is still running: a caller
            // that gives up before the answer gives up on the network.
            let abort = Abort(controller);
            match receiver.await {
                // The answer arrived, so the request is over: the guard is
                // disarmed before it is dropped. Aborting here would cancel the
                // body that the caller still has to read.
                Ok(answer) => {
                    abort.disarm();
                    answer
                }
                Err(_) => Err(Error::provider(ProviderError::new(
                    ProviderErrorKind::Transport,
                    "the fetch task ended without an answer",
                ))),
            }
        })
    }
}

/// Aborts its request when it is dropped while still armed.
struct Abort(Option<AbortController>);

impl Abort {
    /// Keeps the request alive: the answer already arrived, and its body is
    /// still being read by the caller.
    fn disarm(mut self) {
        self.0 = None;
    }
}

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
        let request = request_with(request, signal.as_ref())?;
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
