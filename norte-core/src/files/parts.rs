//! Reading a [`FileSource`] in bounded parts.
//!
//! A multipart or resumable transfer sends the file piece by piece, so memory
//! depends on the part size and never on the file size. The reader keeps at
//! most one part plus the chunk being consumed.

use futures_util::StreamExt as _;

use crate::error::{Error, Result};
use crate::files::FileSource;

/// Yields a source in parts of at most `part_bytes`.
///
/// Only a stream is read incrementally; bytes already in memory are handed out
/// by splitting them, so nothing is copied twice.
pub struct PartReader {
    source: FileSource,
    part_bytes: usize,
    /// What is left of the chunk last read from the stream.
    pending: bytes::Bytes,
}

impl PartReader {
    /// A reader over `source`, one part of at most `part_bytes` at a time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when `part_bytes` is zero.
    pub fn new(source: FileSource, part_bytes: usize) -> Result<Self> {
        if part_bytes == 0 {
            return Err(Error::InvalidInput(
                "a part reader needs a part size above zero".to_owned(),
            ));
        }
        Ok(Self {
            source,
            part_bytes,
            pending: bytes::Bytes::new(),
        })
    }

    /// The next part, or `None` once the source is exhausted.
    ///
    /// # Errors
    ///
    /// Returns the stream's own error when producing a chunk fails.
    pub async fn next_part(&mut self) -> Result<Option<Vec<u8>>> {
        match &mut self.source {
            FileSource::Bytes(bytes) => {
                if bytes.is_empty() {
                    return Ok(None);
                }
                let take = bytes.len().min(self.part_bytes);
                Ok(Some(bytes.split_to(take).to_vec()))
            }
            FileSource::Stream(stream) => {
                let mut part = Vec::new();
                while part.len() < self.part_bytes {
                    if self.pending.is_empty() {
                        match stream.next().await {
                            Some(chunk) => self.pending = chunk?,
                            None => break,
                        }
                    }
                    let take = self
                        .pending
                        .len()
                        .min(self.part_bytes.saturating_sub(part.len()));
                    part.extend_from_slice(&self.pending.split_to(take));
                }
                if part.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(part))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn collect(source: FileSource, part_bytes: usize) -> Result<Vec<Vec<u8>>> {
        let mut reader = PartReader::new(source, part_bytes)?;
        let mut parts = Vec::new();
        while let Some(part) = reader.next_part().await? {
            parts.push(part);
        }
        Ok(parts)
    }

    #[tokio::test]
    async fn in_memory_bytes_are_split_without_copying_the_rest() -> Result<()> {
        let source = FileSource::Bytes(bytes::Bytes::from_static(b"abcdefg"));
        assert_eq!(
            collect(source, 3).await?,
            vec![b"abc".to_vec(), b"def".to_vec(), b"g".to_vec()]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_stream_is_cut_across_chunk_boundaries() -> Result<()> {
        let chunks: Vec<std::result::Result<bytes::Bytes, Error>> = vec![
            Ok(bytes::Bytes::from_static(b"ab")),
            Ok(bytes::Bytes::from_static(b"cdef")),
            Ok(bytes::Bytes::from_static(b"g")),
        ];
        let source = FileSource::Stream(Box::pin(futures_util::stream::iter(chunks)));
        assert_eq!(
            collect(source, 3).await?,
            vec![b"abc".to_vec(), b"def".to_vec(), b"g".to_vec()]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_stream_error_is_returned() -> Result<()> {
        let chunks: Vec<std::result::Result<bytes::Bytes, Error>> = vec![Err(Error::Cancelled)];
        let source = FileSource::Stream(Box::pin(futures_util::stream::iter(chunks)));
        let mut reader = PartReader::new(source, 4)?;
        assert!(matches!(reader.next_part().await, Err(Error::Cancelled)));
        Ok(())
    }

    #[tokio::test]
    async fn an_empty_source_has_no_parts() -> Result<()> {
        let source = FileSource::Bytes(bytes::Bytes::new());
        assert_eq!(collect(source, 4).await?, Vec::<Vec<u8>>::new());
        Ok(())
    }

    #[tokio::test]
    async fn a_zero_part_size_is_refused() {
        let source = FileSource::Bytes(bytes::Bytes::new());
        assert!(PartReader::new(source, 0).is_err());
    }
}
