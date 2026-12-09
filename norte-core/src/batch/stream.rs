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

struct Reader {
    body: norte_types::ByteStream<Error>,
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
            if take > self.limits.line_bytes.saturating_sub(self.partial.len()) {
                return Err(Error::LimitExceeded {
                    what: "batch result line".into(),
                    limit: self.limits.line_bytes,
                });
            }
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
        body,
        chunk: Bytes::new(),
        partial: Vec::new(),
        seen: BTreeSet::new(),
        limits,
    };
    Box::pin(stream::try_unfold(reader, move |mut reader| async move {
        while reader.line().await? {
            if reader.partial.iter().all(u8::is_ascii_whitespace) {
                reader.partial.clear();
                continue;
            }
            if reader.seen.len() >= reader.limits.records {
                return Err(Error::LimitExceeded {
                    what: "batch result records".into(),
                    limit: reader.limits.records,
                });
            }
            let item = decode(&reader.partial)?;
            reader.partial.clear();
            if !reader.seen.insert(item.id.clone()) {
                return Err(Error::Codec("duplicate batch result id".into()));
            }
            return Ok(Some((item, reader)));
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
