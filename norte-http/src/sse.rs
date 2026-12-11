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
/// without a socket. Frames are limited to 8 MiB after normalizing line endings, excluding the
/// blank-line delimiter. [`Self::push`] returns a decode error for oversized input.
/// A rejected decoder stays failed; it never resumes with truncated data.
#[derive(Debug, Default)]
pub struct SseDecoder {
    buffer: Vec<u8>,
    failure: Option<Failure>,
    line_has_bytes: bool,
    skip_lf: bool,
    seen_block: bool,
}

#[derive(Clone, Copy, Debug)]
enum Failure {
    Oversized,
    InvalidUtf8,
}

impl Failure {
    fn error(self) -> Error {
        match self {
            Self::Oversized => oversized(),
            Self::InvalidUtf8 => Error::provider(ProviderError::new(
                ProviderErrorKind::Decode,
                "SSE frame is not valid UTF-8",
            )),
        }
    }
}

impl SseDecoder {
    /// A decoder with an empty buffer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a chunk without ever buffering more than one bounded frame.
    /// Returns completed events in wire order, followed by a terminal decode
    /// error if a frame exceeds 8 MiB or contains invalid UTF-8. Events
    /// completed before that error are preserved. After failure, returns an
    /// empty batch without processing further input.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Result<SseEvent>> {
        if self.failure.is_some() {
            return Vec::new();
        }
        let mut events = Vec::new();
        for line in chunk.split_inclusive(|byte| matches!(byte, b'\r' | b'\n')) {
            if std::mem::take(&mut self.skip_lf) && line == b"\n" {
                continue;
            }
            let (content, ending) = match line.split_last() {
                Some((ending @ (b'\r' | b'\n'), content)) => (content, Some(*ending)),
                _ => (line, None),
            };
            if !content.is_empty() {
                if content.len() > MAX_FRAME_BYTES.saturating_sub(self.buffer.len()) {
                    self.fail(Failure::Oversized, &mut events);
                    break;
                }
                self.buffer.extend_from_slice(content);
                self.line_has_bytes = true;
            }
            let Some(ending) = ending else { continue };
            self.skip_lf = ending == b'\r';
            if std::mem::take(&mut self.line_has_bytes) {
                self.buffer.push(b'\n');
            } else {
                let first = !std::mem::replace(&mut self.seen_block, true);
                match parse_block(&self.buffer, first) {
                    Ok(event) => events.extend(event.map(Ok)),
                    Err(failure) => {
                        self.fail(failure, &mut events);
                        break;
                    }
                }
                self.buffer.clear();
            }
        }
        events
    }

    fn fail(&mut self, failure: Failure, events: &mut Vec<Result<SseEvent>>) {
        self.failure = Some(failure);
        self.buffer.clear();
        events.push(Err(failure.error()));
    }

    /// Ends the stream. An unterminated event is not dispatched, per SSE.
    ///
    /// # Errors
    ///
    /// Returns the terminal decode error if a frame was rejected.
    pub fn finish(&mut self) -> Result<()> {
        self.buffer.clear();
        self.line_has_bytes = false;
        self.failure.map_or(Ok(()), |failure| Err(failure.error()))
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

fn parse_block(block: &[u8], first: bool) -> std::result::Result<Option<SseEvent>, Failure> {
    let text = std::str::from_utf8(block).map_err(|_| Failure::InvalidUtf8)?;
    let text = if first {
        text.strip_prefix('\u{feff}').unwrap_or(text)
    } else {
        text
    };
    let mut event = SseEvent::default();
    let mut data_seen = false;
    let mut seen = false;

    for line in text.split('\n') {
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
                if data_seen {
                    event.data.push('\n');
                }
                event.data.push_str(value);
                data_seen = true;
                seen = true;
            }
            "id" if !value.contains('\0') => {
                event.id = Some(value.to_owned());
                seen = true;
            }
            "retry" if value.bytes().all(|byte| byte.is_ascii_digit()) => {
                if let Ok(millis) = value.parse::<u64>() {
                    event.retry = Some(Duration::from_millis(millis));
                    seen = true;
                }
            }
            _ => {}
        }
    }

    Ok(seen.then_some(event))
}

#[cfg(test)]
#[path = "../tests/unit/sse_tests.rs"]
mod tests;

pub mod json;
