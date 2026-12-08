use std::pin::Pin;
use std::time::Duration;

use futures_core::Stream;
use norte_core::{Error, ProviderError, ProviderErrorKind, Result};

pub(crate) const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

/// A stream of decoded `SSE` events, whatever opened it.
///
/// It lives here rather than beside the HTTP client so a wasm host, which
/// has no socket to open but still decodes a stream it obtained itself, can
/// name it.
pub type SseStream = Pin<Box<dyn Stream<Item = Result<SseEvent>> + Send + 'static>>;

/// One server-sent event, already decoded from the wire.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SseEvent {
    /// The event's name, when the stream named one.
    pub event: Option<String>,
    /// The event's data lines, joined by newlines.
    pub data: String,
    /// The stream's last event id, when it set one.
    pub id: Option<String>,
    /// A reconnection delay the stream asked for, when it asked.
    pub retry: Option<Duration>,
    /// HTTP response status, attached by the shared transport when opening a stream.
    pub response_status: Option<u16>,
    /// Connection retries performed before this response arrived.
    pub transport_retries: Option<u32>,
    /// The provider's id for the request, read from the response headers
    /// (`x-request-id`, `request-id`, `x-goog-request-id`, …) when it sent one.
    pub request_id: Option<String>,
}

/// Incremental `SSE` parser. Feed it raw chunks in any split; it returns the
/// events that completed, keeping the remainder buffered.
///
/// The parser is transport-free and pure, so every vendor mapping can be tested
/// without a socket. Frames are limited to 8 MiB, excluding the blank-line
/// delimiter. [`Self::push`] returns a decode error for oversized input.
/// A rejected decoder stays failed; it never resumes with truncated data.
#[derive(Debug, Default)]
pub struct SseDecoder {
    buffer: Vec<u8>,
    failed: bool,
}

impl SseDecoder {
    /// A decoder with an empty buffer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a chunk without ever buffering more than one bounded frame.
    /// Returns completed events in wire order, followed by a terminal decode
    /// error if a frame exceeds 8 MiB, even when no delimiter arrives. Events
    /// completed before that error are preserved. After failure, returns an
    /// empty batch without processing further input.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Result<SseEvent>> {
        if self.failed {
            return Vec::new();
        }
        let mut events = Vec::new();
        // Delimiters can only end at a newline. Append whole line slices and
        // inspect their tails, rather than checking every byte or rescanning the
        // buffered frame when the next chunk arrives.
        for line in chunk.split_inclusive(|&byte| byte == b'\n') {
            if line.len()
                > MAX_FRAME_BYTES
                    .saturating_add(4)
                    .saturating_sub(self.buffer.len())
            {
                self.failed = true;
                self.buffer.clear();
                events.push(Err(oversized()));
                return events;
            }
            self.buffer.extend_from_slice(line);
            let separator = if self.buffer.ends_with(b"\n\n") {
                2
            } else if self.buffer.ends_with(b"\r\n\r\n") {
                4
            } else {
                0
            };
            // A delimiter prefix may follow a maximum-sized frame across chunks.
            let pending = if separator > 0 {
                separator
            } else if self.buffer.ends_with(b"\r\n\r") {
                3
            } else if self.buffer.ends_with(b"\r\n") {
                2
            } else {
                usize::from(matches!(self.buffer.last(), Some(b'\r' | b'\n')))
            };
            if self.buffer.len().saturating_sub(pending) > MAX_FRAME_BYTES {
                self.failed = true;
                self.buffer.clear();
                events.push(Err(oversized()));
                return events;
            }
            if separator > 0 {
                let frame = self
                    .buffer
                    .len()
                    .checked_sub(separator)
                    .and_then(|end| self.buffer.get(..end));
                if let Some(event) = frame.and_then(parse_block) {
                    events.push(Ok(event));
                }
                self.buffer.clear();
            }
        }
        events
    }

    /// Ends the stream. An unterminated event is not dispatched, per `SSE`.
    ///
    /// # Errors
    ///
    /// Returns a decode error for a previously rejected frame or an oversized
    /// final frame whose trailing bytes could have begun a delimiter.
    pub fn finish(&mut self) -> Result<()> {
        if self.failed || self.buffer.len() > MAX_FRAME_BYTES {
            self.failed = true;
            self.buffer.clear();
            return Err(oversized());
        }
        self.buffer.clear();
        Ok(())
    }

    /// Whether the buffer holds a partial event.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }
}

pub(crate) fn oversized() -> Error {
    Error::provider(ProviderError::new(
        ProviderErrorKind::Decode,
        "SSE frame exceeds the 8 MiB limit",
    ))
}

fn parse_block(block: &[u8]) -> Option<SseEvent> {
    let text = String::from_utf8_lossy(block);
    let mut event = SseEvent::default();
    let mut data = Vec::new();
    let mut seen = false;

    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "event" => {
                event.event = Some(value.to_owned());
                seen = true;
            }
            "data" => {
                data.push(value.to_owned());
                seen = true;
            }
            "id" => {
                event.id = Some(value.to_owned());
                seen = true;
            }
            "retry" => {
                if let Ok(millis) = value.parse::<u64>() {
                    event.retry = Some(Duration::from_millis(millis));
                    seen = true;
                }
            }
            _ => {}
        }
    }

    if !seen {
        return None;
    }
    event.data = data.join("\n");
    Some(event)
}

#[cfg(test)]
#[path = "../tests/unit/sse_tests.rs"]
mod tests;

pub mod json;
