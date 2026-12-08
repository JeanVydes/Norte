//! Where a citation points, and what it costs.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::id::{BlobId, ProviderId};

/// Where a citation's source lives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum CitationSource {
    /// A URL.
    Url(String),
    /// Bytes held in the blob store.
    Blob(BlobId),
    /// A file the provider holds.
    ProviderFile {
        /// The provider that holds the file.
        provider: ProviderId,
        /// The provider's id for the file.
        file_id: String,
    },
    /// A character range in the cited document, `start` included and `end`
    /// excluded.
    Range {
        /// The first character of the range.
        start: u32,
        /// One past the last character of the range.
        end: u32,
    },
    /// A vendor citation the neutral model does not structure; the payload is the
    /// vendor's own citation object, kept so attribution survives without a
    /// lossy guess.
    Extension {
        /// The vendor's namespace.
        namespace: String,
        /// The vendor's citation object, kept verbatim.
        data: Value,
    },
}

/// A provider-neutral reference attached to text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    /// Where the citation points.
    pub source: CitationSource,
    /// A display title, where the provider gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl Citation {
    /// How many bytes this citation holds, for a stream's memory budget.
    ///
    /// Every variant is counted: a URL is as real as a title, a provider file
    /// names two strings, and an extension keeps the vendor's whole object.
    #[must_use]
    pub fn held(&self) -> usize {
        let source = match &self.source {
            CitationSource::Url(url) => url.len(),
            CitationSource::Blob(_) => std::mem::size_of::<BlobId>(),
            CitationSource::ProviderFile { provider, file_id } => {
                provider.as_str().len().saturating_add(file_id.len())
            }
            CitationSource::Range { .. } => std::mem::size_of::<(u32, u32)>(),
            CitationSource::Extension { namespace, data } => {
                namespace.len().saturating_add(data.to_string().len())
            }
        };
        source.saturating_add(self.title.as_deref().map_or(0, str::len))
    }
}
