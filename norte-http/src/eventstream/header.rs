//! The header block of an AWS `EventStream` frame: typed name/value pairs.
//!
//! Every header is a name, a one-byte type tag and a value whose width the tag
//! gives. The reader is a cursor over the frame's bytes that returns `None` on
//! short input instead of indexing, so a truncated or hostile header block is a
//! decode error and never a panic.

use std::collections::BTreeMap;

use bytes::Bytes;

use super::malformed;
use norte_core::{Error, Result};

/// One value of an event-stream header, as its type tag says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderValue {
    /// A boolean.
    Bool(bool),
    /// An 8-bit signed integer.
    Byte(i8),
    /// A 16-bit signed integer.
    Int16(i16),
    /// A 32-bit signed integer.
    Int32(i32),
    /// A 64-bit signed integer.
    Int64(i64),
    /// A byte array.
    Bytes(Bytes),
    /// A UTF-8 string.
    String(String),
    /// Milliseconds since the Unix epoch.
    Timestamp(i64),
    /// A 16-byte UUID.
    Uuid([u8; 16]),
}

impl HeaderValue {
    /// The value as text, when it is a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }
}

/// A cursor over a byte slice that never indexes past its end.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn i8(&mut self) -> Option<i8> {
        Some(i8::from_be_bytes([self.u8()?]))
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn i16(&mut self) -> Option<i16> {
        Some(i16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    fn uuid(&mut self) -> Option<[u8; 16]> {
        self.take(16)?.try_into().ok()
    }

    fn text(&mut self, count: usize) -> Option<String> {
        std::str::from_utf8(self.take(count)?)
            .ok()
            .map(ToOwned::to_owned)
    }

    fn string(&mut self) -> Option<String> {
        let length = usize::from(self.u16()?);
        self.text(length)
    }
}

/// Every header of one frame, refusing a name twice and a count past the limit.
pub(super) fn parse(bytes: &[u8], max_headers: usize) -> Result<BTreeMap<String, HeaderValue>> {
    let mut reader = Reader::new(bytes);
    let mut headers = BTreeMap::new();
    while !reader.is_empty() {
        let name = reader
            .string()
            .ok_or_else(|| malformed("truncated header name"))?;
        let value = value(&mut reader)?;
        if headers.insert(name.clone(), value).is_some() {
            return Err(malformed(&format!("header `{name}` appears twice")));
        }
        if headers.len() > max_headers {
            return Err(malformed("too many headers"));
        }
    }
    Ok(headers)
}

/// One header value, read by its type tag.
fn value(reader: &mut Reader<'_>) -> Result<HeaderValue> {
    let tag = reader
        .u8()
        .ok_or_else(|| malformed("truncated header type"))?;
    let value = match tag {
        0 => HeaderValue::Bool(true),
        1 => HeaderValue::Bool(false),
        2 => HeaderValue::Byte(reader.i8().ok_or_else(short)?),
        3 => HeaderValue::Int16(reader.i16().ok_or_else(short)?),
        4 => HeaderValue::Int32(reader.i32().ok_or_else(short)?),
        5 => HeaderValue::Int64(reader.i64().ok_or_else(short)?),
        6 => {
            let length = usize::from(reader.u16().ok_or_else(short)?);
            let bytes = reader.take(length).ok_or_else(short)?;
            HeaderValue::Bytes(Bytes::copy_from_slice(bytes))
        }
        7 => HeaderValue::String(reader.string().ok_or_else(short)?),
        8 => HeaderValue::Timestamp(reader.i64().ok_or_else(short)?),
        9 => HeaderValue::Uuid(reader.uuid().ok_or_else(short)?),
        other => return Err(malformed(&format!("unknown header type {other}"))),
    };
    Ok(value)
}

fn short() -> Error {
    malformed("truncated header value")
}

#[cfg(test)]
#[path = "../../tests/unit/eventstream_header_tests.rs"]
mod tests;
