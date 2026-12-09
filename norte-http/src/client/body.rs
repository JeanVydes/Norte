//! Reading a response body under the shared cap, and decoding its `SSE` stream.
//!
//! The cap is the same for every caller: a hostile or broken server cannot make
//! the client buffer without end. And a stream is decoded the same way whether
//! the response came from this client or from a port a host supplied, so the
//! event shape, the metadata attached to the first event, and the error mapping
//! live here once.

use std::time::Duration;

use futures_core::Stream;
use futures_util::StreamExt;
use reqwest::Response;
use serde_json::Value;

use norte_core::{Error, ProviderError, ProviderErrorKind, Result};

use crate::sse::SseStream;

/// How much of a response body is read before it is refused.
use crate::limit::MAX_RESPONSE_BYTES;

/// The headers a provider names its request with, in the order they are tried.
/// `OpenAI` (and the routers that copy it) use `x-request-id`, `Anthropic`
/// `request-id`, and `Google` `x-goog-request-id`.
const REQUEST_ID_HEADERS: [&str; 3] = ["x-request-id", "request-id", "x-goog-request-id"];

/// Reads a response body under [`MAX_RESPONSE_BYTES`].
///
/// # Errors
///
/// Returns a transport error when the body cannot be read, and a limit error
/// when it is larger than the cap.
pub(crate) async fn read_bounded(response: Response) -> Result<Vec<u8>> {
    let mut body = response;
    let mut bytes = Vec::new();
    while let Some(chunk) = body.chunk().await.map_err(super::transport)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err(Error::LimitExceeded {
                what: "response body".to_owned(),
                limit: MAX_RESPONSE_BYTES,
            });
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Reads a response body as `JSON`.
///
/// # Errors
///
/// Returns what [`read_bounded`] returns, and a `JSON` error when the body is
/// not a document.
pub(crate) async fn read_json(response: Response) -> Result<Value> {
    let bytes = read_bounded(response).await?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes).map_err(Error::from)
}

/// The provider's request id, whichever of its usual headers carries it.
pub(crate) fn request_id(headers: &reqwest::header::HeaderMap) -> Option<String> {
    REQUEST_ID_HEADERS.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
    })
}

/// Fails the stream with a transport error when the provider stays silent for
/// longer than `idle`, so a stalled answer cannot hang a turn forever.
pub(crate) fn guard_idle(stream: SseStream, idle: Option<Duration>) -> SseStream {
    Box::pin(guard_items(stream, idle))
}

/// The same guard over any item, which is what the port's body needs.
pub(crate) fn guard_items<T: Send + 'static>(
    stream: impl Stream<Item = Result<T>> + Send + 'static,
    idle: Option<Duration>,
) -> std::pin::Pin<Box<dyn Stream<Item = Result<T>> + Send>> {
    let Some(idle) = idle else {
        return Box::pin(stream);
    };
    // One concrete stream type for both arms, so the guard is a plain stream.
    let stream: std::pin::Pin<Box<dyn Stream<Item = Result<T>> + Send>> = Box::pin(stream);
    Box::pin(futures_util::stream::unfold(
        Some(stream),
        move |state| async move {
            let mut stream = state?;
            match tokio::time::timeout(idle, stream.next()).await {
                Ok(Some(item)) => Some((item, Some(stream))),
                Ok(None) => None,
                Err(_elapsed) => Some((Err(stalled(idle)), None)),
            }
        },
    ))
}

/// The error for a provider that went silent mid-stream. It is a transport
/// failure the transport does not retry, because the provider may still be
/// working on the request.
fn stalled(idle: Duration) -> Error {
    Error::provider(
        ProviderError::new(
            ProviderErrorKind::Transport,
            format!("no event from the provider for {idle:?}"),
        )
        .with_extension(super::STAGE, Value::from("timeout")),
    )
}
