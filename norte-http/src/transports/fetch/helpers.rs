//! The small pieces of a browser fetch: the method, the `JavaScript` failure,
//! and the body as a `Send` stream.
//!
//! The reader is a `JavaScript` object and cannot cross a thread, but the port's
//! body is `Send`: the reader stays on this thread, in a task of its own, and the
//! bytes cross through a channel. That is what makes the stream `Send` without an
//! `unsafe impl`.

use bytes::Bytes;
use futures_core::stream::Stream;
use js_sys::{Reflect, Uint8Array};
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{ReadableStream, ReadableStreamDefaultReader};

use crate::port::HttpMethod;

pub(super) fn method(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
    }
}

/// A `JavaScript` failure, as the transport error it is.
pub(super) fn js(error: JsValue) -> Error {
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
///
/// The task ends when the stream is dropped, even if the server has gone quiet:
/// the read is raced against the channel closing, so a pending `read()` is not
/// what keeps it alive. The reader is cancelled on the way out instead of
/// leaving the connection open for the rest of a body nobody reads.
pub(super) fn stream_of(stream: ReadableStream) -> impl Stream<Item = Result<Bytes>> {
    let (sender, receiver) = tokio::sync::mpsc::channel::<Result<Bytes>>(8);
    let reader = stream
        .get_reader()
        .dyn_into::<ReadableStreamDefaultReader>();
    wasm_bindgen_futures::spawn_local(async move {
        let reader = match reader {
            Ok(reader) => reader,
            Err(_) => {
                let _ = sender
                    .send(Err(Error::provider(ProviderError::new(
                        ProviderErrorKind::Transport,
                        "the browser refused a response reader",
                    ))))
                    .await;
                return;
            }
        };
        loop {
            // The read and the closing of the channel are awaited together:
            // when the consumer goes away the read is abandoned, not waited on.
            let read = JsFuture::from(reader.read());
            let closed = sender.closed();
            let read = std::pin::pin!(read);
            let closed = std::pin::pin!(closed);
            let outcome = futures_util::future::select(read, closed).await;
            let result = match outcome {
                futures_util::future::Either::Left((result, _closed)) => result,
                futures_util::future::Either::Right(((), _read)) => {
                    // The body was dropped: nobody waits for the rest.
                    cancel(&reader);
                    return;
                }
            };
            match result {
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
                        cancel(&reader);
                        return;
                    };
                    let bytes = Bytes::from(Uint8Array::new(&value).to_vec());
                    if sender.send(Ok(bytes)).await.is_err() {
                        cancel(&reader);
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

/// Tells the browser the rest of the body is not wanted, so it can stop the
/// transfer instead of buffering it for a reader that is gone.
///
/// Cancelling is best effort: the stream is being abandoned anyway, and a
/// browser that refuses it leaves nothing to report to.
fn cancel(reader: &ReadableStreamDefaultReader) {
    let _ = reader.cancel();
}
