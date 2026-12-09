//! Header values determined by the physical body.

use super::{Headers, PreparedBody};

/// Settles the headers a body decides: its length, and its media type.
///
/// The body knows what it carries and the headers may say otherwise, so the
/// body wins: a `content-type` beside a body of another type is a request that
/// describes two different things. Multipart is the exception: its type carries
/// the boundary, which only the transport that assembles it can generate, so the
/// type is dropped and the transport writes it.
///
/// A length that contradicts the bytes is the same kind of lie. It runs before
/// authentication, because a signature covers the request that is sent,
/// `content-length` and `content-type` included.
pub(super) fn settle_body_headers(
    headers: &mut Headers,
    body: &PreparedBody,
    content_type: Option<String>,
) -> norte_core::Result<()> {
    headers.remove("content-length");
    match body {
        PreparedBody::Bytes(bytes) => headers
            .append("content-length", bytes.len().to_string())
            .map_err(norte_core::Error::from)?,
        PreparedBody::Stream {
            content_length: Some(length),
            ..
        } => headers
            .append("content-length", length.to_string())
            .map_err(norte_core::Error::from)?,
        PreparedBody::Empty | PreparedBody::Multipart(_) | PreparedBody::Stream { .. } => {}
    }
    headers.remove("content-type");
    if let Some(content_type) = content_type {
        headers
            .append("content-type", content_type)
            .map_err(norte_core::Error::from)?;
    }
    Ok(())
}

/// Counts actual bytes as a producer yields them, without pre-buffering a file.
/// Never yield the chunk that exceeds the declared size. An early producer EOF
/// is a single error, not an apparently successful shorter upload.
pub(super) fn with_length(
    stream: crate::port::BodyStream,
    length: Option<u64>,
) -> crate::port::BodyStream {
    use futures_util::StreamExt as _;
    let Some(length) = length else { return stream };
    Box::pin(futures_util::stream::unfold(
        Some((stream, length)),
        |state| async move {
            let (mut stream, remaining) = state?;
            match stream.next().await {
                Some(Ok(bytes)) => {
                    let left = u64::try_from(bytes.len())
                        .ok()
                        .and_then(|n| remaining.checked_sub(n));
                    match left {
                        Some(left) => Some((Ok(bytes), Some((stream, left)))),
                        None => Some((Err(length_error()), None)),
                    }
                }
                Some(Err(error)) => Some((Err(error), None)),
                None if remaining != 0 => Some((Err(length_error()), None)),
                None => None,
            }
        },
    ))
}

fn length_error() -> norte_core::Error {
    norte_core::Error::InvalidInput("stream body does not match its declared length".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use futures_util::StreamExt as _;

    #[tokio::test]
    async fn validates_length_without_replaying_or_buffering() {
        for (chunks, length, valid) in [
            (vec!["a", "bc"], 3, true),
            (vec!["a"], 3, false),
            (vec!["a", "bc"], 2, false),
        ] {
            let stream = Box::pin(futures_util::stream::iter(
                chunks
                    .into_iter()
                    .map(|s| Ok(Bytes::from_static(s.as_bytes()))),
            ));
            let mut body = with_length(stream, Some(length));
            let mut bytes = Vec::new();
            let mut errors = 0;
            while let Some(chunk) = body.next().await {
                match chunk {
                    Ok(chunk) => bytes.extend_from_slice(&chunk),
                    Err(_) => errors += 1,
                }
            }
            assert_eq!(errors, usize::from(!valid));
            assert_eq!(
                bytes,
                if valid {
                    b"abc".as_slice()
                } else {
                    b"a".as_slice()
                }
            );
        }
    }
}
