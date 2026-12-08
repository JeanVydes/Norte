//! Decoding a stream that is not `SSE`.
//!
//! `NDJSON` and a bare `JSON` sequence carry the same `JSON` documents without
//! the `data:` prefix and the blank-line framing, so the only difference the
//! decoder sees is where a document ends: a line, or a value that closed.
//!
//! Both keep the same bound as the `SSE` decoder: a frame over 8 MiB fails, and
//! a failed decoder never resumes.

use norte_core::Result;

use super::{MAX_FRAME_BYTES, SseEvent, oversized};
use crate::StreamFraming;

/// A decoder for a stream that is not `SSE`.
#[derive(Debug, Default)]
pub struct JsonDecoder {
    buffer: Vec<u8>,
    failed: bool,
}

impl JsonDecoder {
    /// A decoder with an empty buffer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a chunk and returns the documents that completed.
    ///
    /// For [`StreamFraming::Ndjson`] a document is one line; for
    /// [`StreamFraming::JsonSequence`] it is a value that parses, which the
    /// decoder finds by trying the buffer as it grows.
    pub fn push(&mut self, chunk: &[u8], framing: StreamFraming) -> Vec<Result<SseEvent>> {
        if self.failed {
            return Vec::new();
        }
        self.buffer.extend_from_slice(chunk);
        if self.buffer.len() > MAX_FRAME_BYTES {
            self.failed = true;
            self.buffer.clear();
            return vec![Err(oversized())];
        }
        match framing {
            StreamFraming::Ndjson => self.lines(),
            StreamFraming::Sse | StreamFraming::JsonSequence => self.values(),
        }
    }

    /// Every complete line of the buffer, as an event.
    fn lines(&mut self) -> Vec<Result<SseEvent>> {
        let mut events = Vec::new();
        while let Some(end) = self.buffer.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=end).collect();
            let text = String::from_utf8_lossy(&line);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            events.push(Ok(SseEvent {
                data: text.to_owned(),
                ..SseEvent::default()
            }));
        }
        events
    }

    /// Every complete `JSON` value of the buffer, as an event.
    ///
    /// The longest prefix that parses is taken; a partial value stays buffered.
    fn values(&mut self) -> Vec<Result<SseEvent>> {
        let mut events = Vec::new();
        loop {
            let text = String::from_utf8_lossy(&self.buffer);
            let trimmed = text.trim_start();
            let skipped = text.len().saturating_sub(trimmed.len());
            let Some(end) = complete_value(trimmed) else {
                self.buffer.drain(..skipped.min(self.buffer.len()));
                return events;
            };
            let value = trimmed.get(..end).unwrap_or_default().to_owned();
            self.buffer.drain(..skipped.saturating_add(end));
            events.push(Ok(SseEvent {
                data: value,
                ..SseEvent::default()
            }));
        }
    }

    /// Whether the buffer holds a partial document.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }
}

/// The length of the first complete `JSON` value in `text`, if one is there.
fn complete_value(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (position, character) in text.char_indices() {
        if in_string {
            match character {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match character {
            '"' => in_string = true,
            '{' | '[' => depth = depth.saturating_add(1),
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(position.saturating_add(character.len_utf8()));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
#[path = "../../tests/unit/json_framing_tests.rs"]
mod tests;
