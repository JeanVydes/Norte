//! The AWS `EventStream` framing: binary frames of headers and a payload.
//!
//! Reference: the Amazon `EventStream` specification (Smithy 2.0). A frame is a
//! prelude (total length, headers length, their `CRC32`), the header block, the
//! payload and a final `CRC32` over everything before it. All integers are
//! big-endian and the fixed overhead is 16 bytes.
//!
//! It is framing only: nothing here knows what a payload means. That is each
//! wire's business, in its own crate (`norte-bedrock` reads `Converse` events
//! from it), and keeping the two apart is what lets any AWS binary stream
//! reuse it.
//!
//! The decoder is incremental, like [`SseDecoder`](crate::SseDecoder): bytes
//! arrive in arbitrary chunks, and a frame is decoded only once all of it is
//! there. A frame that fails its checksum or its structure is a decode error,
//! and the decoder never resynchronizes by scanning for the next frame: a
//! corrupted stream is over.

mod header;

use std::collections::BTreeMap;

use bytes::{Bytes, BytesMut};
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};

pub use header::HeaderValue;

/// The fixed per-frame cost: the prelude and the trailing checksum.
pub const OVERHEAD: usize = 16;

/// The prelude: two lengths and the checksum that covers them.
const PRELUDE: usize = 12;

/// The bounds the decoder keeps, as a policy of the host's resources rather
/// than of the protocol: the service's own limits are its business.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventStreamLimits {
    /// The largest frame accepted, headers and payload together.
    pub max_frame_bytes: usize,
    /// The largest payload accepted.
    pub max_payload_bytes: usize,
    /// The most headers one frame may carry.
    pub max_headers: usize,
    /// How many undecoded bytes may accumulate before the input is refused: a
    /// stream of partial frames cannot grow the buffer without end.
    pub max_buffered_bytes: usize,
}

impl Default for EventStreamLimits {
    fn default() -> Self {
        Self {
            max_frame_bytes: 16 * 1024 * 1024,
            max_payload_bytes: 16 * 1024 * 1024,
            max_headers: 128,
            max_buffered_bytes: 32 * 1024 * 1024,
        }
    }
}

/// One decoded frame: its headers and its payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventStreamMessage {
    /// The headers, by name.
    pub headers: BTreeMap<String, HeaderValue>,
    /// The payload, opaque to the framing.
    pub payload: Bytes,
}

impl EventStreamMessage {
    /// The value of header `name`, as text.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(HeaderValue::as_str)
    }
}

/// Incremental AWS `EventStream` decoder. Feed it raw chunks in any split; it
/// returns the frames that completed, keeping the remainder buffered.
///
/// A rejected decoder stays failed: after a bad checksum, an impossible length
/// or an oversized frame it returns nothing more, and [`Self::finish`] reports
/// the failure instead of pretending the stream ended cleanly.
#[derive(Clone, Debug)]
pub struct EventStreamDecoder {
    buffer: BytesMut,
    limits: EventStreamLimits,
    failed: bool,
}

impl Default for EventStreamDecoder {
    fn default() -> Self {
        Self::new(EventStreamLimits::default())
    }
}

impl EventStreamDecoder {
    /// A decoder under `limits`, with an empty buffer.
    #[must_use]
    pub fn new(limits: EventStreamLimits) -> Self {
        Self {
            buffer: BytesMut::new(),
            limits,
            failed: false,
        }
    }

    /// Appends a chunk and returns the frames that completed, in wire order.
    ///
    /// A frame is returned only once all of it arrived; a chunk may end in the
    /// middle of a prelude, a header or a payload, and the rest is kept until
    /// the next one. After a failure the batch ends with the error.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Result<EventStreamMessage>> {
        let mut messages = Vec::new();
        if self.failed {
            return messages;
        }
        self.buffer.extend_from_slice(chunk);
        if self.buffer.len() > self.limits.max_buffered_bytes {
            self.failed = true;
            self.buffer.clear();
            messages.push(Err(error("event-stream buffered bytes exceed the limit")));
            return messages;
        }
        loop {
            match self.frame() {
                Ok(None) => return messages,
                Ok(Some(message)) => messages.push(Ok(message)),
                Err(error) => {
                    self.failed = true;
                    self.buffer.clear();
                    messages.push(Err(error));
                    return messages;
                }
            }
        }
    }

    /// Ends the stream. A frame that was still incomplete is an error: the
    /// stream promised more than it delivered.
    ///
    /// # Errors
    ///
    /// Returns the failure that ended a rejected decoder, or a decode error
    /// when leftover bytes hold a partial frame.
    pub fn finish(&mut self) -> Result<()> {
        if self.failed {
            return Err(error("event-stream decoder already failed"));
        }
        if self.buffer.is_empty() {
            return Ok(());
        }
        self.buffer.clear();
        Err(error("event-stream ended inside a frame"))
    }

    /// Whether the buffer holds a partial frame.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// One frame, if a whole one is buffered.
    fn frame(&mut self) -> Result<Option<EventStreamMessage>> {
        let Some(prelude) = self.buffer.get(..PRELUDE) else {
            return Ok(None);
        };
        let total = read_u32(prelude)?;
        let headers_length = read_u32(prelude.get(4..8).unwrap_or_default())?;
        let prelude_crc = read_u32(prelude.get(8..12).unwrap_or_default())?;
        if crc32(prelude.get(..8).unwrap_or_default()) != prelude_crc {
            return Err(error("event-stream prelude checksum mismatch"));
        }
        let total =
            usize::try_from(total).map_err(|_| error("event-stream frame length does not fit"))?;
        let headers_length = usize::try_from(headers_length)
            .map_err(|_| error("event-stream header length does not fit"))?;
        if total < OVERHEAD.saturating_add(headers_length) || total > self.limits.max_frame_bytes {
            return Err(error("event-stream frame length is out of bounds"));
        }
        let payload_length = total
            .checked_sub(OVERHEAD)
            .and_then(|rest| rest.checked_sub(headers_length))
            .ok_or_else(|| error("event-stream frame length is out of bounds"))?;
        if payload_length > self.limits.max_payload_bytes {
            return Err(error("event-stream payload exceeds the limit"));
        }
        if self.buffer.len() < total {
            return Ok(None);
        }
        let frame = self.buffer.split_to(total);
        let message_crc = read_u32(frame.get(total.saturating_sub(4)..).unwrap_or_default())?;
        if crc32(frame.get(..total.saturating_sub(4)).unwrap_or_default()) != message_crc {
            return Err(error("event-stream message checksum mismatch"));
        }
        let headers_start = PRELUDE;
        let headers_end = headers_start.saturating_add(headers_length);
        let headers = frame.get(headers_start..headers_end).unwrap_or_default();
        let payload = frame
            .get(headers_end..total.saturating_sub(4))
            .unwrap_or_default();
        let headers = header::parse(headers, self.limits.max_headers)?;
        Ok(Some(EventStreamMessage {
            headers,
            payload: Bytes::copy_from_slice(payload),
        }))
    }
}

/// A decode error of this framing, as the provider error every wire reports.
pub(crate) fn malformed(reason: &str) -> Error {
    error(reason)
}

/// The decode error for a reason, named as this framing's.
fn error(reason: &str) -> Error {
    Error::provider(ProviderError::new(
        ProviderErrorKind::Decode,
        format!("AWS event stream: {reason}"),
    ))
}

fn read_u32(bytes: &[u8]) -> Result<u32> {
    let found = bytes
        .get(..4)
        .and_then(|slice| <[u8; 4]>::try_from(slice).ok());
    found
        .map(u32::from_be_bytes)
        .ok_or_else(|| error("truncated integer"))
}

/// The `CRC32` (IEEE 802.3, the one zlib uses) of `bytes`.
fn crc32(bytes: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(bytes);
    hasher.finalize()
}

#[cfg(test)]
#[path = "../tests/unit/eventstream_tests.rs"]
mod tests;
