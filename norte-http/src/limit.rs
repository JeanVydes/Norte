//! Reading a response body under the shared cap.
//!
//! A hostile or broken server cannot make a client buffer without end: every
//! body is read through here, whether it came from the native client or from a
//! port a host supplied.

use bytes::Bytes;
use futures_util::StreamExt;
use norte_core::{Error, Result};
use serde_json::Value;

use crate::port::HttpResponse;

/// How much of a response body is read before it is refused.
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

/// Reads a response body as `JSON`, under the shared cap.
///
/// # Errors
///
/// Returns the stream's own error, a limit error when the body is too large, and
/// a `JSON` error when it is not a document.
pub async fn read_json(response: HttpResponse) -> Result<Value> {
    let bytes = read_bounded(response).await?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

/// Decode the wire's concrete response type directly, without constructing a JSON tree.
/// An empty response is not implicitly a successful nullable record.
///
/// # Errors
/// Reports the stream, byte budget or schema error.
pub async fn read_dto<T: serde::de::DeserializeOwned>(response: HttpResponse) -> Result<T> {
    let bytes = read_bounded(response).await?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Codec(e.to_string()))
}

/// Reads a response body under [`MAX_RESPONSE_BYTES`].
///
/// # Errors
///
/// Returns the stream's own error, and a limit error when the body is larger
/// than the cap.
pub async fn read_bounded(response: HttpResponse) -> Result<Vec<u8>> {
    read_with_limit(response, MAX_RESPONSE_BYTES).await
}

pub(crate) async fn read_with_limit(response: HttpResponse, limit: usize) -> Result<Vec<u8>> {
    let mut body = response.body;
    let mut bytes = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk: Bytes = chunk?;
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(Error::LimitExceeded {
                what: "response body".to_owned(),
                limit,
            });
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
