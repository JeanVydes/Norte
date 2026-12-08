//! The conversation of a `Converse` request: its messages and the content
//! blocks inside them.
//!
//! A content block is an untagged enum whose variants each serialize one
//! member of the wire's union (`{"text": …}`, `{"toolUse": …}`), so a block is
//! exactly one member by construction: an object carrying two is not
//! representable. [`ContentBlock::Vendor`] is the one open variant, for a block
//! AWS sent that this crate re-emits verbatim rather than modelling.

use serde::Serialize;
use serde_json::Value;

use super::request::CachePoint;
use super::tools::{ReasoningContent, ToolResult, ToolUse};

/// One turn of the conversation.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Message {
    pub role: WireRole,
    pub content: Vec<ContentBlock>,
}

/// The two roles `Converse` knows: an instruction is the `system` field, and a
/// tool result is content of a user turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WireRole {
    User,
    Assistant,
}

/// One block of a message's content: exactly one member of the union.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum ContentBlock {
    Text(TextMember),
    Image(ImageMember),
    Document(DocumentMember),
    Video(VideoMember),
    Audio(AudioMember),
    ToolUse(ToolUseMember),
    ToolResult(ToolResultMember),
    Reasoning(ReasoningMember),
    CachePoint(CachePointMember),
    /// A block AWS sent that the adapter keeps as it is.
    Vendor(Value),
}

/// `{"text": "…"}`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TextMember {
    pub text: String,
}

/// `{"image": …}`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ImageMember {
    pub image: Media,
}

/// `{"document": …}`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct DocumentMember {
    pub document: Media,
}

/// `{"video": …}`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct VideoMember {
    pub video: Media,
}

/// `{"audio": …}`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct AudioMember {
    pub audio: Media,
}

/// `{"toolUse": …}`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ToolUseMember {
    #[serde(rename = "toolUse")]
    pub value: ToolUse,
}

/// `{"toolResult": …}`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ToolResultMember {
    #[serde(rename = "toolResult")]
    pub value: ToolResult,
}

/// `{"reasoningContent": …}`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ReasoningMember {
    #[serde(rename = "reasoningContent")]
    pub value: ReasoningContent,
}

/// `{"cachePoint": …}`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct CachePointMember {
    #[serde(rename = "cachePoint")]
    pub value: CachePoint,
}

impl ContentBlock {
    pub(crate) fn text(text: impl Into<String>) -> Self {
        Self::Text(TextMember { text: text.into() })
    }

    pub(crate) fn cache_point(ttl: Option<String>) -> Self {
        Self::CachePoint(CachePointMember {
            value: CachePoint::new(ttl),
        })
    }

    pub(crate) fn tool_use(value: ToolUse) -> Self {
        Self::ToolUse(ToolUseMember { value })
    }

    pub(crate) fn tool_result(value: ToolResult) -> Self {
        Self::ToolResult(ToolResultMember { value })
    }

    pub(crate) fn reasoning(value: ReasoningContent) -> Self {
        Self::Reasoning(ReasoningMember { value })
    }

    /// The media block of `kind`, carrying `media`.
    pub(crate) fn media(kind: MediaKind, media: Media) -> Self {
        match kind {
            MediaKind::Image => Self::Image(ImageMember { image: media }),
            MediaKind::Document => Self::Document(DocumentMember { document: media }),
            MediaKind::Video => Self::Video(VideoMember { video: media }),
            MediaKind::Audio => Self::Audio(AudioMember { audio: media }),
        }
    }
}

/// The kind of media a block carries, which decides its member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Image,
    Document,
    Video,
    Audio,
}

/// A media block: its format, its source and, for a document, its name.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Media {
    pub format: String,
    pub source: MediaSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Where a media block's bytes are: inline, or a location the service reads.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum MediaSource {
    Bytes(String),
    S3Location(S3Location),
}

/// An `S3` object the service reads itself.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct S3Location {
    pub uri: String,
}
