//! Reading a fetch answer: its error text, bounded, and the request itself.

use bytes::Bytes;
use futures_core::stream::Stream;
use web_sys::ReadableStream;

use super::helpers::stream_of;

/// Reads an error body as text, under the shared cap.
///
/// Returns what was read and whether it was cut short, so the error can say a
/// body was truncated instead of pretending it ended. The status is still the
/// answer's, not the read's: a truncated body explains a bad error message, it
/// does not change what the provider said.
pub(super) async fn read_text(stream: ReadableStream) -> (String, bool) {
    use futures_util::StreamExt as _;
    let mut body: std::pin::Pin<Box<dyn Stream<Item = Result<Bytes, norte_core::Error>>>> =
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
