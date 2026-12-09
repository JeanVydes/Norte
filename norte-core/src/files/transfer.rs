//! Sending and reading a file's bytes.
//!
//! A file may be a few kilobytes or several gigabytes, so the port moves it as
//! a source and a stream rather than a `Vec<u8>`, and the bounded helpers are
//! for the consumers that genuinely need it whole.
//!
//! [`PartReader`](crate::PartReader) cuts a source into parts for a transfer,
//! one part at a time.

use crate::domain::media::MimeType;
use crate::error::{Error, Result};
use crate::files::ProviderFileRef;

/// What an upload is asked to send.
///
/// It names no media kind: the adapter does not need to know whether the bytes
/// are an image in a message, a document for embeddings or a JSONL batch.
///
/// It is not `Clone`: a [`FileSource::Stream`] can be consumed once, so a
/// request that could be cloned would promise a replay the bytes may not allow.
#[non_exhaustive]
pub struct FileUploadRequest {
    /// The filename the provider records.
    pub filename: String,
    /// The media type of the bytes.
    pub mime: MimeType,
    /// The bytes, whole or as a stream.
    pub source: crate::files::FileSource,
    /// What the file is for, where the wire takes one.
    pub purpose: Option<String>,
    /// How long it should live, where the wire takes a policy.
    pub expiration: Option<FileExpiration>,
}

impl std::fmt::Debug for FileUploadRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileUploadRequest")
            .field("filename", &self.filename)
            .field("mime", &self.mime)
            .field("source", &self.source)
            .field("purpose", &self.purpose)
            .field("expiration", &self.expiration)
            .finish_non_exhaustive()
    }
}

impl FileUploadRequest {
    /// An upload of `source` named `filename`, of type `mime`.
    #[must_use]
    pub fn new(filename: impl Into<String>, mime: MimeType, source: FileSource) -> Self {
        Self {
            filename: filename.into(),
            mime,
            source,
            purpose: None,
            expiration: None,
        }
    }

    /// Sets the purpose.
    #[must_use]
    pub fn with_purpose(mut self, purpose: impl Into<String>) -> Self {
        self.purpose = Some(purpose.into());
        self
    }

    /// Sets the expiration.
    #[must_use]
    pub fn with_expiration(mut self, expiration: FileExpiration) -> Self {
        self.expiration = Some(expiration);
        self
    }

    /// The whole source in memory, failing past `limit` bytes.
    ///
    /// Adapters use it for a wire that cannot stream a request body; a caller
    /// that must not materialize a large file checks the capabilities first.
    /// It consumes the source, because a stream can be read once, so an
    /// adapter reads the fields it needs before calling it.
    ///
    /// # Errors
    ///
    /// Returns the source's error, or [`Error::LimitExceeded`] past `limit`.
    pub async fn bytes_with_limit(self, limit: usize) -> Result<Vec<u8>> {
        self.source.bytes_with_limit(limit).await
    }
}

/// How long a file should live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileExpiration {
    /// Keep it for this long after the provider creates it.
    After(std::time::Duration),
    /// Keep it until it is deleted.
    Never,
}

/// The bytes an upload sends.
///
/// Either already in memory or produced as it is consumed, so a multi-gigabyte
/// file never has to be held whole.
#[non_exhaustive]
pub enum FileSource {
    /// Bytes already materialized.
    Bytes(bytes::Bytes),
    /// A stream, consumed once.
    Stream(norte_types::ByteStream<crate::Error>),
    /// A stream with a verified byte count, for length-prefixed protocols.
    SizedStream(crate::files::SizedFileStream),
}

impl std::fmt::Debug for FileSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bytes(bytes) => f.debug_tuple("Bytes").field(&bytes.len()).finish(),
            Self::Stream(_) => f.write_str("Stream(..)"),
            Self::SizedStream(stream) => f
                .debug_tuple("SizedStream")
                .field(&stream.remaining())
                .finish(),
        }
    }
}

impl FileSource {
    /// A single-use stream whose total length the caller knows in advance.
    #[must_use]
    pub fn stream_with_length(bytes: norte_types::ByteStream<crate::Error>, length: u64) -> Self {
        Self::SizedStream(crate::files::SizedFileStream::new(bytes, length))
    }

    /// An empty source, for taking a source out of a request in place.
    #[must_use]
    pub fn empty() -> Self {
        Self::Bytes(bytes::Bytes::new())
    }

    /// The length, when it is known without consuming the source.
    #[must_use]
    pub fn len(&self) -> Option<u64> {
        match self {
            Self::Bytes(bytes) => Some(u64::try_from(bytes.len()).unwrap_or(u64::MAX)),
            Self::Stream(_) => None,
            Self::SizedStream(stream) => Some(stream.remaining()),
        }
    }

    /// Whether it is known to be empty. An unknown-length stream is not.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == Some(0)
    }

    /// The whole source in memory, failing past `limit` bytes.
    ///
    /// # Errors
    ///
    /// Returns the stream's error, or [`Error::LimitExceeded`] past `limit`.
    pub async fn bytes_with_limit(self, limit: usize) -> Result<Vec<u8>> {
        match self {
            Self::Bytes(bytes) => {
                if bytes.len() > limit {
                    return Err(Error::LimitExceeded {
                        what: "file upload".to_owned(),
                        limit,
                    });
                }
                Ok(bytes.to_vec())
            }
            Self::Stream(stream) => norte_types::collect_with_limit(stream, limit).await,
            Self::SizedStream(stream) => {
                norte_types::collect_with_limit(Box::pin(stream), limit).await
            }
        }
    }
}

/// A file's content as it arrives.
pub struct FileDownload {
    /// The bytes, chunk by chunk.
    pub body: norte_types::ByteStream<crate::Error>,
    /// The length the provider announced, when it did.
    pub content_length: Option<u64>,
    /// The media type the provider announced.
    pub mime: Option<MimeType>,
    /// The headers the response carried besides those, for a caller that needs
    /// a range, an etag or a disposition.
    pub headers: norte_types::Headers,
}

impl std::fmt::Debug for FileDownload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileDownload")
            .field("content_length", &self.content_length)
            .field("mime", &self.mime)
            .field("headers", &self.headers)
            .finish_non_exhaustive()
    }
}

impl FileDownload {
    /// The whole content in memory, failing past `limit` bytes.
    ///
    /// # Errors
    ///
    /// Returns the body's error, or [`Error::LimitExceeded`] past `limit`.
    pub async fn collect_with_limit(self, limit: usize) -> Result<Vec<u8>> {
        norte_types::collect_with_limit(self.body, limit).await
    }
}

/// What a delete reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDeleteResult {
    /// The reference that was deleted.
    pub reference: ProviderFileRef,
    /// Whether the provider confirmed the removal.
    pub deleted: bool,
}

impl FileDeleteResult {
    /// A result for `reference`.
    #[must_use]
    pub fn new(reference: ProviderFileRef, deleted: bool) -> Self {
        Self { reference, deleted }
    }
}
