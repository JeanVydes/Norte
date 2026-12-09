//! Walking a provider's file collection, one opaque page at a time.

use serde::{Deserialize, Serialize};

use crate::files::FileMetadata;

/// An opaque page cursor, as a provider handed it out.
///
/// It is opaque on purpose: `OpenAI` and `Anthropic` use cursors, `Gemini` a page
/// token, and none of them is an offset this crate could compute.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileCursor(String);

impl FileCursor {
    /// Wraps a cursor the provider returned.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The cursor as the provider wrote it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a list operation asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileListRequest {
    /// Where to continue from, from a previous page.
    pub cursor: Option<FileCursor>,
    /// How many entries to ask for, where the wire takes a size.
    pub limit: Option<u32>,
    /// The purpose to keep, where the wire filters by it.
    pub purpose: Option<String>,
}

impl FileListRequest {
    /// The first page, with no filter.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Continues from `cursor`.
    #[must_use]
    pub fn with_cursor(mut self, cursor: FileCursor) -> Self {
        self.cursor = Some(cursor);
        self
    }

    /// Asks for at most `limit` entries.
    #[must_use]
    pub fn with_limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Keeps only files with `purpose`.
    #[must_use]
    pub fn with_purpose(mut self, purpose: impl Into<String>) -> Self {
        self.purpose = Some(purpose.into());
        self
    }
}

/// One page of a listing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilePage {
    /// The files on this page.
    pub files: Vec<FileMetadata>,
    /// Where the next page starts, or `None` at the end.
    pub next_cursor: Option<FileCursor>,
}

impl FilePage {
    /// A page of `files` that continues at `next_cursor`.
    #[must_use]
    pub fn new(files: Vec<FileMetadata>, next_cursor: Option<FileCursor>) -> Self {
        Self { files, next_cursor }
    }
}
