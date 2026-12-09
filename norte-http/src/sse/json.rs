//! Incremental newline-delimited and concatenated JSON framing.
//!
//! Bound one document, not one transport chunk. Preserve the original bytes
//! across reads; a UTF-8 character may straddle any chunk boundary.

use norte_core::{Error, ProviderError, ProviderErrorKind, Result};

use super::{MAX_FRAME_BYTES, SseEvent, oversized};
use crate::StreamFraming;

#[derive(Debug, Default)]
enum ValueEnd {
    #[default]
    Start,
    Compound(usize),
    String,
    Literal(usize),
    Number,
}

/// Incremental decoder for newline-delimited or concatenated JSON values.
#[derive(Debug, Default)]
pub struct JsonDecoder {
    buffer: Vec<u8>,
    end: ValueEnd,
    quoted: bool,
    escape: bool,
    failed: bool,
}

impl JsonDecoder {
    /// An empty decoder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns complete frames in order. A malformed frame terminates decoding.
    pub fn push(&mut self, chunk: &[u8], framing: StreamFraming) -> Vec<Result<SseEvent>> {
        let mut events = Vec::new();
        if self.failed {
            return events;
        }
        for &byte in chunk {
            let result = match framing {
                StreamFraming::Ndjson if byte == b'\n' => self.emit(&mut events),
                StreamFraming::Ndjson => self.append(byte),
                StreamFraming::JsonSequence => self.sequence(byte, &mut events),
                StreamFraming::Sse => Err(invalid()),
            };
            if let Err(error) = result {
                self.failed = true;
                self.buffer.clear();
                events.push(Err(error));
                break;
            }
        }
        events
    }

    fn sequence(&mut self, byte: u8, events: &mut Vec<Result<SseEvent>>) -> Result<()> {
        if matches!(self.end, ValueEnd::Number)
            && !matches!(byte, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
        {
            self.emit(events)?;
        }
        if matches!(self.end, ValueEnd::Start) {
            if matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
                return Ok(());
            }
            self.end = match byte {
                b'{' | b'[' => ValueEnd::Compound(1),
                b'"' => {
                    self.quoted = true;
                    ValueEnd::String
                }
                b't' | b'n' => ValueEnd::Literal(4),
                b'f' => ValueEnd::Literal(5),
                b'-' | b'0'..=b'9' => ValueEnd::Number,
                _ => return Err(invalid()),
            };
            return self.append(byte);
        }
        self.append(byte)?;
        if self.quoted {
            if self.escape {
                self.escape = false;
            } else if byte == b'\\' {
                self.escape = true;
            } else if byte == b'"' {
                self.quoted = false;
                if matches!(self.end, ValueEnd::String) {
                    self.emit(events)?;
                }
            }
        } else {
            match &mut self.end {
                ValueEnd::Compound(_) if byte == b'"' => self.quoted = true,
                ValueEnd::Compound(depth) => match byte {
                    b'{' | b'[' => *depth = depth.saturating_add(1),
                    b'}' | b']' => {
                        *depth = depth.saturating_sub(1);
                        if *depth == 0 {
                            self.emit(events)?;
                        }
                    }
                    _ => {}
                },
                ValueEnd::Literal(n) if self.buffer.len() == *n => self.emit(events)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn append(&mut self, byte: u8) -> Result<()> {
        if self.buffer.len() >= MAX_FRAME_BYTES {
            return Err(oversized());
        }
        self.buffer.push(byte);
        Ok(())
    }

    fn emit(&mut self, events: &mut Vec<Result<SseEvent>>) -> Result<()> {
        self.end = ValueEnd::Start;
        let text = std::str::from_utf8(&self.buffer)
            .map_err(|_| invalid())?
            .trim_matches([' ', '\t', '\r', '\n']);
        if !text.is_empty() {
            serde_json::from_str::<serde::de::IgnoredAny>(text).map_err(|_| invalid())?;
            events.push(Ok(SseEvent {
                data: text.to_owned(),
                ..SseEvent::default()
            }));
        }
        self.buffer.clear();
        Ok(())
    }

    /// Completes the final document, or rejects incomplete input.
    ///
    /// # Errors
    ///
    /// Returns a decode error on invalid UTF-8, malformed JSON or incomplete input.
    pub fn finish(&mut self) -> Result<Option<SseEvent>> {
        if self.failed {
            return Err(invalid());
        }
        let mut events = Vec::new();
        self.emit(&mut events)?;
        events.pop().transpose()
    }

    /// Whether no bytes of an unfinished document remain.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }
}

fn invalid() -> Error {
    Error::provider(ProviderError::new(
        ProviderErrorKind::Decode,
        "invalid or incomplete JSON stream frame",
    ))
}

#[cfg(test)]
#[path = "../../tests/unit/json_framing_tests.rs"]
mod tests;
