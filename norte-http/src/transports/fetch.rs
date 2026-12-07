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

use bytes::Bytes;
use futures_core::stream::Stream;
use js_sys::{Reflect, Uint8Array};
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, AbortSignal, Headers, ReadableStream, ReadableStreamDefaultReader, Request,
    RequestInit, Response,
};

use crate::port::{
    Body, HttpHead, HttpMethod, HttpRequest, HttpResponse, HttpTransport, TransportFuture,
};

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
        let mut url = request.profile.endpoint(&request.path)?;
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
            },
            body: Box::pin(stream_of(body)),
        })
    }
}

/// Reads an error body as text, under the shared cap.
///
/// Returns what was read and whether it was cut short, so the error can say a
/// body was truncated instead of pretending it ended. The status is still the
/// answer's, not the read's: a truncated body explains a bad error message, it
/// does not change what the provider said.
async fn read_text(stream: ReadableStream) -> (String, bool) {
    use futures_util::StreamExt as _;
    let mut body: std::pin::Pin<Box<dyn Stream<Item = Result<Bytes>>>> =
        Box::pin(stream_of(stream));
    let mut bytes = Vec::new();
    let mut complete = true;
    while let Some(chunk) = body.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(_) => {
                complete = false;
                break;
            }
        };
        if bytes.len().saturating_add(chunk.len()) > crate::ported::MAX_RESPONSE_BYTES {
            complete = false;
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    (String::from_utf8_lossy(&bytes).into_owned(), complete)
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

fn method(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
    }
}

/// A `JavaScript` failure, as the transport error it is.
fn js(error: JsValue) -> Error {
    let message = error
        .as_string()
        .or_else(|| {
            Reflect::get(&error, &JsValue::from_str("message"))
                .ok()
                .and_then(|value| value.as_string())
        })
        .unwrap_or_else(|| "the fetch call failed".to_owned());
    Error::provider(ProviderError::new(ProviderErrorKind::Transport, message))
}

/// Reads a `ReadableStream` chunk by chunk, until it reports that it is done.
///
/// The reader is a `JavaScript` object and cannot cross a thread, but the port's
/// body is `Send`. So the reader stays on this thread, in a task of its own, and
/// the bytes cross through a channel, which is what makes the returned stream
/// `Send` without an `unsafe impl`.
fn stream_of(stream: ReadableStream) -> impl Stream<Item = Result<Bytes>> {
    let (sender, receiver) = tokio::sync::mpsc::channel::<Result<Bytes>>(8);
    let reader = stream
        .get_reader()
        .dyn_into::<ReadableStreamDefaultReader>();
    wasm_bindgen_futures::spawn_local(async move {
        let Some(reader) = reader.ok() else {
            return;
        };
        loop {
            match JsFuture::from(reader.read()).await {
                Ok(result) => {
                    let done = Reflect::get(&result, &JsValue::from_str("done"))
                        .ok()
                        .and_then(|value| value.as_bool())
                        .unwrap_or(false);
                    if done {
                        return;
                    }
                    let Some(value) = Reflect::get(&result, &JsValue::from_str("value")).ok()
                    else {
                        return;
                    };
                    let bytes = Bytes::from(Uint8Array::new(&value).to_vec());
                    if sender.send(Ok(bytes)).await.is_err() {
                        return;
                    }
                }
                Err(error) => {
                    let _ = sender.send(Err(js(error))).await;
                    return;
                }
            }
        }
    });
    tokio_stream::wrappers::ReceiverStream::new(receiver)
}
