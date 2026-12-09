//! What a provider reports about one file.

use chrono::{DateTime, Utc};

use crate::domain::media::MimeType;
use crate::files::ProviderFileRef;

/// What a provider reports about one file.
///
/// Every field is optional and an absent one stays absent: no field is filled
/// in with a guess. `None` means the provider said nothing, which is not the
/// same as `Some(false)` or `Some(0)`, and an absent expiration is not a
/// promise of infinite retention.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileMetadata {
    /// The reference that addresses it.
    pub reference: ProviderFileRef,
    /// The filename the provider recorded.
    pub filename: Option<String>,
    /// The human-readable display name, where the provider keeps one apart
    /// from the filename.
    pub display_name: Option<String>,
    /// The media type the provider reports.
    pub mime: Option<MimeType>,
    /// The size in bytes, as the provider reports it.
    pub size_bytes: Option<u64>,
    /// What the file is for, as the provider names it.
    pub purpose: Option<String>,
    /// The processing state, when the provider exposes one.
    pub state: Option<FileState>,
    /// Where the file came from.
    pub origin: Option<FileOrigin>,
    /// Whether the content can be downloaded through the API.
    pub downloadable: Option<bool>,
    /// When the provider created it.
    pub created_at: Option<DateTime<Utc>>,
    /// When the provider last changed it.
    pub updated_at: Option<DateTime<Utc>>,
    /// When the provider says it stops being usable.
    pub expires_at: Option<DateTime<Utc>>,
    /// A checksum the provider reports for the content.
    pub checksum: Option<FileChecksum>,
    /// Anything else the provider sent, under its own key.
    pub extensions: std::collections::BTreeMap<String, serde_json::Value>,
}

impl FileMetadata {
    /// Metadata for `reference`, with nothing else known.
    #[must_use]
    pub fn new(reference: ProviderFileRef) -> Self {
        Self {
            reference,
            filename: None,
            display_name: None,
            mime: None,
            size_bytes: None,
            purpose: None,
            state: None,
            origin: None,
            downloadable: None,
            created_at: None,
            updated_at: None,
            expires_at: None,
            checksum: None,
            extensions: std::collections::BTreeMap::new(),
        }
    }

    /// Whether the file has expired at `now`.
    #[must_use]
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|expires_at| expires_at <= now)
    }
}

/// The processing state of a remote file.
///
/// A successful upload response does not by itself mean the file is usable:
/// only the provider's own state does, so [`Ready`](Self::Ready) is set when the
/// provider says so and never inferred from an HTTP status.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FileState {
    /// Accepted and still being processed; not yet usable for inference.
    Processing,
    /// Processed and available.
    Ready,
    /// Processing failed.
    Failed,
    /// Past its expiration.
    Expired,
    /// A state this crate does not model, kept as the provider spelled it.
    Unknown(String),
}

/// Where a remote file came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FileOrigin {
    /// Transferred to the provider by the caller.
    Uploaded,
    /// Produced by the provider itself, such as a tool artifact.
    Generated,
    /// An object that already existed in external storage and was registered
    /// with the provider instead of copied.
    Registered,
    /// An origin this crate does not model, kept as the provider spelled it.
    Unknown(String),
}

/// A checksum a provider reports, with the algorithm it used.
///
/// It is deliberately not [`Digest`](crate::Digest): that is Norte's own content address, a
/// SHA-256 of bytes it hashed itself. A provider's checksum may use another
/// algorithm, and a value merely reported is not a value verified locally.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileChecksum {
    /// The algorithm the provider used.
    pub algorithm: ChecksumAlgorithm,
    /// The value, as the provider wrote it.
    pub value: String,
}

/// A checksum algorithm a provider reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ChecksumAlgorithm {
    /// SHA-256, hex.
    Sha256,
    /// MD5, as `OpenAI`'s Uploads API accepts and reports it.
    Md5,
}

/// The digest a provider reports for a file, when it reports a SHA-256.
///
/// It is the provider's value, which is comparable with
/// [`Digest`](crate::Digest) only in value, not in meaning: one is reported by
/// the provider, the other is what Norte hashed itself.
#[must_use]
pub fn reported_digest(checksum: Option<&FileChecksum>) -> Option<&str> {
    checksum
        .filter(|checksum| checksum.algorithm == ChecksumAlgorithm::Sha256)
        .map(|checksum| checksum.value.as_str())
}
