//! Guarding a stream against a provider that stops sending.
//!
//! The idle guard is the one policy a stream needs whatever opened it: a
//! stalled answer must not hang a turn forever. It works on any item, so both
//! the `SSE` stream of a model answer and the raw body of a port response use
//! it.

use std::time::Duration;

use futures_core::Stream;
use futures_util::StreamExt;
use serde_json::Value;

use norte_core::{Error, ProviderError, ProviderErrorKind, Result};

use crate::sse::SseStream;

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
