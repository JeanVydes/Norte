//! The body of a `wasi:http` exchange: writing the request's bytes into the
//! host's stream, and reading the response's back.
//!
//! The host owns the buffering: a write waits for capacity with the pollable it
//! subscribes to, and a read may come back empty because nothing is ready yet,
//! which is not the end. Only a closed stream is.

use std::pin::Pin;

use bytes::Bytes;
use futures_core::stream::Stream;
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use wasip2::http::types;
use wasip2::http::types::{IncomingBody, OutgoingBody};
use wasip2::io::streams::StreamError;

use crate::prepared::PreparedBody;

pub(super) fn write_body(body: &OutgoingBody, request: PreparedBody) -> Result<()> {
    let bytes: &[u8] = match &request {
        PreparedBody::Empty => &[],
        PreparedBody::Bytes(bytes) => bytes,
        PreparedBody::Multipart(_) | PreparedBody::Stream { .. } => {
            return Err(transport(
                "a body this port cannot write: it has no boundary to assemble a multipart one, and it writes bytes, not a stream",
            ));
        }
    };
    let stream = body
        .write()
        .map_err(|()| transport("the host refused a body stream"))?;
    let mut written = 0;
    while written < bytes.len() {
        let ready = stream.check_write().map_err(stream_error)?;
        if ready == 0 {
            let pollable = stream.subscribe();
            pollable.block();
            drop(pollable);
            continue;
        }
        let room = usize::try_from(ready)
            .unwrap_or(usize::MAX)
            .min(bytes.len().saturating_sub(written));
        let chunk = bytes
            .get(written..written.saturating_add(room))
            .unwrap_or(&[]);
        stream.write(chunk).map_err(stream_error)?;
        written = written.saturating_add(chunk.len());
    }
    stream.blocking_write_and_flush(&[]).map_err(stream_error)?;
    drop(stream);
    Ok(())
}

/// Reads the response body, one host-permitted chunk at a time.
///
/// A read may come back empty because the host has nothing ready yet; that is
/// not the end of the stream. Only [`StreamError::Closed`] is.
pub(super) fn read_incoming(incoming: IncomingBody) -> impl Stream<Item = Result<Bytes>> {
    let state = incoming.stream().ok().map(|stream| (stream, incoming));
    futures_util::stream::unfold(state, |state| async move {
        let (stream, incoming) = state?;
        loop {
            match stream.blocking_read(64 * 1024) {
                Ok(bytes) if bytes.is_empty() => {}
                Ok(bytes) => return Some((Ok(Bytes::from(bytes)), Some((stream, incoming)))),
                Err(StreamError::Closed) => {
                    drop(stream);
                    let _ = types::IncomingBody::finish(incoming);
                    return None;
                }
                Err(error) => return Some((Err(stream_error(error)), None)),
            }
        }
    })
}

pub(super) fn stream_error(error: StreamError) -> Error {
    transport(&format!("the stream failed: {error:?}"))
}

/// Reads a response body to its end, under the shared cap.
pub(super) async fn read_all(incoming: IncomingBody) -> Result<Vec<u8>> {
    use futures_util::StreamExt as _;
    let mut body: Pin<Box<dyn futures_core::Stream<Item = Result<Bytes>> + Send>> =
        Box::pin(read_incoming(incoming));
    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk?;
        if bytes.len().saturating_add(chunk.len()) > crate::ported::MAX_RESPONSE_BYTES {
            return Err(Error::LimitExceeded {
                what: "response body".to_owned(),
                limit: crate::ported::MAX_RESPONSE_BYTES,
            });
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// A transport failure, named as such.
pub(super) fn transport(message: &str) -> Error {
    Error::provider(ProviderError::new(
        ProviderErrorKind::Transport,
        message.to_owned(),
    ))
}
