//! A byte stream shared by the HTTP transport and the provider-file port.
//!
//! Both layers move bytes that may not fit in memory: a provider answer arrives
//! as it is generated, and a file upload may be several gigabytes. The stream is
//! defined once here, in the crate both depend on, so neither has to know the
//! other's types.

use std::pin::Pin;

use bytes::Bytes;
use futures_core::stream::Stream;

use crate::error::Error;

/// Bytes as they arrive, each chunk owned.
///
/// The error type is a parameter because each layer has its own: this crate's
/// [`Error`] is the default, and a crate above it that has a richer error
/// spells it out. The stream itself is defined once, here, so the transport and
/// the file port move the same type.
pub type ByteStream<E = Error> =
    Pin<Box<dyn Stream<Item = std::result::Result<Bytes, E>> + Send + 'static>>;

/// Reads a whole stream, failing once it holds more than `limit` bytes.
///
/// This is the bounded helper for a consumer that genuinely needs the bytes in
/// memory, such as a media adapter resolving one image. A consumer that can
/// process the stream as it arrives should not call it: the point of the stream
/// is that the whole payload never has to be held.
///
/// # Errors
///
/// Returns the stream's own error when producing a chunk fails, and
/// [`Error::LimitExceeded`] as soon as the accumulated length passes `limit`.
///
/// It is generic over the stream's error so a caller above this crate keeps its
/// own error type: the limit failure is converted into it with `From`.
pub async fn collect_with_limit<E>(
    mut stream: ByteStream<E>,
    limit: usize,
) -> std::result::Result<Vec<u8>, E>
where
    E: From<Error>,
{
    use futures_util::StreamExt as _;

    let mut out = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        let length = out.len().checked_add(chunk.len());
        match length {
            Some(length) if length <= limit => out.extend_from_slice(&chunk),
            _ => {
                return Err(E::from(Error::LimitExceeded {
                    what: "byte stream".to_owned(),
                    limit,
                }));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(chunks: &[&'static [u8]]) -> ByteStream {
        let owned: Vec<std::result::Result<Bytes, Error>> = chunks
            .iter()
            .map(|chunk| Ok(Bytes::from_static(chunk)))
            .collect();
        Box::pin(futures_util::stream::iter(owned))
    }

    #[tokio::test]
    async fn a_stream_collects_up_to_its_limit() {
        let bytes = collect_with_limit(stream(&[b"ab", b"cd"]), 4)
            .await
            .expect("within the limit");
        assert_eq!(bytes, b"abcd");

        let error = collect_with_limit(stream(&[b"ab", b"cd"]), 3)
            .await
            .expect_err("one byte over");
        assert!(matches!(error, Error::LimitExceeded { limit: 3, .. }));
    }

    #[tokio::test]
    async fn a_stream_error_is_returned() {
        let failed: ByteStream = Box::pin(futures_util::stream::iter(vec![Err(Error::Cancelled)]));
        assert!(matches!(
            collect_with_limit(failed, 8).await,
            Err(Error::Cancelled)
        ));
    }
}
