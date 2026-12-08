//! The in-flight content of a stream: one partial per open part, and what each
//! one costs against the stream's budget.
//!
//! A partial is what the wire has sent so far for one index; it becomes a
//! neutral [`Part`](norte_core::Part) only when it closes.

use super::{CallId, Citation, MediaKind, MediaMetadata, MimeType, ReasoningVisibility};

/// Content that is still arriving at one index.
#[derive(Clone, Debug)]
pub(super) enum Partial {
    Text {
        text: String,
        citations: Vec<Citation>,
    },
    Reasoning {
        visibility: ReasoningVisibility,
        text: String,
    },
    Refusal {
        text: String,
    },
    ToolCall {
        call_id: CallId,
        name: String,
        arguments: String,
    },
    Media {
        kind: MediaKind,
        mime: MimeType,
        metadata: MediaMetadata,
        bytes: Vec<u8>,
    },
}

impl Partial {
    /// How many bytes this partial holds, for the stream's total budget.
    ///
    /// A citation costs what it carries, not just its title: a URL citation
    /// has no title and is not free, and a source can be a vendor extension
    /// whose whole payload is kept.
    pub(super) fn held(&self) -> usize {
        match self {
            Self::Text { text, citations } => text
                .len()
                .saturating_add(citations.iter().map(Citation::held).sum()),
            Self::Reasoning { text, .. } | Self::Refusal { text } => text.len(),
            Self::ToolCall {
                name, arguments, ..
            } => name.len().saturating_add(arguments.len()),
            Self::Media { bytes, .. } => bytes.len(),
        }
    }
}

/// Whether a media chunk ends its part.
///
/// The wire carries a flag; the fold acts on an answer, so the flag becomes one
/// before it gets there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MediaChunkEnd {
    /// More bytes follow.
    More,
    /// This chunk completes the part.
    Last,
}

impl MediaChunkEnd {
    /// Whether this chunk completes the part.
    pub(super) fn is_last(self) -> bool {
        self == Self::Last
    }
}
