//! Backpressured, bounded JSONL processing for HTTP responses and Files downloads.
use super::{ItemId, ItemResult};
use crate::{Error, Result};
use bytes::{Buf, Bytes};
use futures_core::Stream;
use futures_util::{StreamExt, stream};
use std::{collections::BTreeSet, pin::Pin};

/// Bounded live batch results. Dropping this stream drops the underlying body.
pub type ResultStream<T> = Pin<Box<dyn Stream<Item = Result<ItemResult<T>>> + Send>>;

/// Limits apply before growing the line buffer or storing another correlation key.
#[derive(Clone, Copy, Debug)]
pub struct ResultLimits {
    /// Maximum number of bytes in a single record, excluding its newline.
    pub line_bytes: usize,
    /// Maximum number of correlated records. Caps memory for duplicate detection.
    pub records: usize,
}

impl Default for ResultLimits {
    fn default() -> Self {
        Self {
            line_bytes: 8 * 1024 * 1024,
            records: 100_000,
        }
    }
}

impl ResultLimits {
    pub(super) fn check_line(self, previous: usize, additional: usize) -> Result<()> {
        if additional > self.line_bytes.saturating_sub(previous) {
            return Err(Error::LimitExceeded {
                what: "batch result line".into(),
                limit: self.line_bytes,
            });
        }
        Ok(())
    }

    pub(super) fn decode_line<T>(
        self,
        seen: &mut BTreeSet<ItemId>,
        line: &[u8],
        decode: impl FnOnce(&[u8]) -> Result<ItemResult<T>>,
    ) -> Result<Option<ItemResult<T>>> {
        if line.iter().all(u8::is_ascii_whitespace) {
            return Ok(None);
        }
        if seen.len() >= self.records {
            return Err(Error::LimitExceeded {
                what: "batch result records".into(),
                limit: self.records,
            });
        }
        let item = decode(line)?;
        if !seen.insert(item.id.clone()) {
            return Err(Error::Codec("duplicate batch result id".into()));
        }
        Ok(Some(item))
    }
}

struct Reader {
    body: stream::Fuse<norte_types::ByteStream<Error>>,
    chunk: Bytes,
    partial: Vec<u8>,
    seen: BTreeSet<ItemId>,
    limits: ResultLimits,
}

impl Reader {
    async fn line(&mut self) -> Result<bool> {
        loop {
            if self.chunk.is_empty() {
                let Some(chunk) = self.body.next().await else {
                    return Ok(!self.partial.is_empty());
                };
                self.chunk = chunk?;
            }
            let delimiter = self.chunk.iter().position(|byte| *byte == b'\n');
            let take = delimiter.unwrap_or(self.chunk.len());
            self.limits.check_line(self.partial.len(), take)?;
            self.partial.extend_from_slice(&self.chunk.split_to(take));
            if delimiter.is_some() {
                self.chunk.advance(1);
                return Ok(true);
            }
        }
    }
}

/// Decode at most one record per poll result. Keeps one supplied transport
/// chunk, one bounded line, and a bounded set of correlation keys; never holds
/// the full file. For an existing Files download, pass its owned `body`.
pub fn stream_jsonl<T: Send + 'static>(
    body: norte_types::ByteStream<Error>,
    limits: ResultLimits,
    decode: fn(&[u8]) -> Result<ItemResult<T>>,
) -> ResultStream<T> {
    let reader = Reader {
        body: body.fuse(),
        chunk: Bytes::new(),
        partial: Vec::new(),
        seen: BTreeSet::new(),
        limits,
    };
    Box::pin(stream::try_unfold(reader, move |mut reader| async move {
        while reader.line().await? {
            let item = reader
                .limits
                .decode_line(&mut reader.seen, &reader.partial, decode)?;
            reader.partial.clear();
            if let Some(item) = item {
                return Ok(Some((item, reader)));
            }
        }
        Ok(None)
    }))
}

/// A bounded outgoing wire body assembled one native batch record at a time.
/// Both JSON escaping and separators count toward the aggregate budget.
pub struct BatchBody {
    bytes: Vec<u8>,
    limit: usize,
}
impl BatchBody {
    /// Start an empty, lazy buffer.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
        }
    }
    /// Append wire punctuation without crossing the cap.
    ///
    /// # Errors
    /// Returns a limit error without retaining any part of an oversized fragment.
    pub fn literal(&mut self, fragment: &[u8]) -> Result<()> {
        if fragment.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(self.overflow());
        }
        self.bytes.extend_from_slice(fragment);
        Ok(())
    }
    fn overflow(&self) -> Error {
        Error::LimitExceeded {
            what: "native batch request bytes".into(),
            limit: self.limit,
        }
    }
    /// Reject an oversized host request before invoking its wire codec. This local
    /// per-item bound is separate from the aggregate native wire envelope limit.
    ///
    /// # Errors
    /// Fails on an invalid or oversized serialized host representation.
    pub fn check_item(&self, item: &crate::ModelRequest) -> Result<()> {
        crate::wire::encode_json_bounded(item, self.limit, "batch host item bytes").map(drop)
    }
    /// Append one native JSON value, accounting for escaped and multibyte contents.
    ///
    /// # Errors
    /// Returns a limit or encoding error without appending a partial value.
    pub fn json(&mut self, value: &impl serde::Serialize) -> Result<()> {
        let encoded = crate::wire::encode_json_bounded(
            value,
            self.limit.saturating_sub(self.bytes.len()),
            "native batch request bytes",
        )
        .map_err(|e| {
            if matches!(e, Error::LimitExceeded { .. }) {
                self.overflow()
            } else {
                e
            }
        })?;
        self.literal(&encoded)
    }
    /// Transfer the completed bytes without serializing them again.
    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// Lazily prepare native rows during Serde sequence serialization. Pair with a
/// bounded writer; only one native row is constructed at a time.
pub struct PreparedRows<'a, I, F> {
    input: &'a [I],
    prepare: F,
    error: std::cell::RefCell<Option<Error>>,
}
impl<'a, I, F> PreparedRows<'a, I, F> {
    /// Borrow the source rows; conversion errors retain their domain type.
    pub fn new(input: &'a [I], prepare: F) -> Self {
        Self {
            input,
            prepare,
            error: std::cell::RefCell::default(),
        }
    }
    /// Return the original conversion error in preference to Serde's diagnostic.
    ///
    /// # Errors
    /// Propagates validation, byte-limit or serialization failures.
    pub fn finish<T>(&self, encoded: Result<T>) -> Result<T> {
        self.error.take().map_or(encoded, Err)
    }
}
impl<I, F, T> serde::Serialize for PreparedRows<'_, I, F>
where
    F: Fn(&I) -> Result<T>,
    T: serde::Serialize,
{
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::{Error as _, SerializeSeq};
        let mut seq = serializer.serialize_seq(Some(self.input.len()))?;
        for item in self.input {
            match (self.prepare)(item) {
                Ok(row) => seq.serialize_element(&row)?,
                Err(e) => {
                    self.error.replace(Some(e));
                    return Err(S::Error::custom("invalid native batch row"));
                }
            }
        }
        seq.end()
    }
}
