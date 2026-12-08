//! What a part offers once it exists: the text it carries, the call or result
//! it is, the continuity token it holds, and the cost of its media.
//!
//! The enum itself is in [`super`]; these are the questions the rest of the
//! crate asks it, kept apart so the data model stays readable.

use super::{Part, TextPart, ToolCallPart, ToolResultPart};
use crate::domain::continuity::ContinuityToken;
use crate::domain::media::{MediaPart, MediaSource};

impl Part {
    /// A text part.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(TextPart::new(text))
    }

    /// The text of a text, reasoning or refusal part.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Part::Text(text) => Some(&text.text),
            Part::Reasoning(reasoning) => Some(&reasoning.text),
            Part::Refusal(refusal) => Some(&refusal.text),
            Part::ToolCall(_)
            | Part::ToolResult(_)
            | Part::Media(_)
            | Part::ProviderToolCall(_)
            | Part::ProviderToolResult(_)
            | Part::Extension(_) => None,
        }
    }

    /// The part, when it is a call to a host tool.
    #[must_use]
    pub fn as_tool_call(&self) -> Option<&ToolCallPart> {
        match self {
            Part::ToolCall(call) => Some(call),
            Part::Text(_)
            | Part::Reasoning(_)
            | Part::Refusal(_)
            | Part::ToolResult(_)
            | Part::Media(_)
            | Part::ProviderToolCall(_)
            | Part::ProviderToolResult(_)
            | Part::Extension(_) => None,
        }
    }

    /// The part, when it is the result of a host tool call.
    #[must_use]
    pub fn as_tool_result(&self) -> Option<&ToolResultPart> {
        match self {
            Part::ToolResult(result) => Some(result),
            Part::Text(_)
            | Part::Reasoning(_)
            | Part::Refusal(_)
            | Part::ToolCall(_)
            | Part::Media(_)
            | Part::ProviderToolCall(_)
            | Part::ProviderToolResult(_)
            | Part::Extension(_) => None,
        }
    }

    /// The part, when it is media.
    #[must_use]
    pub fn as_media(&self) -> Option<&MediaPart> {
        match self {
            Part::Media(media) => Some(media),
            Part::Text(_)
            | Part::Reasoning(_)
            | Part::Refusal(_)
            | Part::ToolCall(_)
            | Part::ToolResult(_)
            | Part::ProviderToolCall(_)
            | Part::ProviderToolResult(_)
            | Part::Extension(_) => None,
        }
    }

    /// The continuity token the part carries, when it carries one.
    #[must_use]
    pub fn continuity(&self) -> Option<&ContinuityToken> {
        match self {
            Part::Text(part) => part.continuity.as_ref(),
            Part::Reasoning(part) => part.continuity.as_ref(),
            Part::ToolCall(part) => part.continuity.as_ref(),
            Part::ProviderToolCall(part) => part.continuity.as_ref(),
            Part::ProviderToolResult(part) => part.continuity.as_ref(),
            Part::Media(_) | Part::ToolResult(_) | Part::Refusal(_) | Part::Extension(_) => None,
        }
    }

    /// Whether this part carries media bytes that must be checked against the
    /// inline threshold.
    #[must_use]
    pub fn inline_media_len(&self) -> usize {
        match self {
            Part::Media(media) => media.inline_len(),
            Part::Text(_)
            | Part::Reasoning(_)
            | Part::Refusal(_)
            | Part::ToolCall(_)
            | Part::ToolResult(_)
            | Part::ProviderToolCall(_)
            | Part::ProviderToolResult(_)
            | Part::Extension(_) => 0,
        }
    }

    /// The same part with its continuity token removed, used when an adapter
    /// decides the token cannot be replayed.
    #[must_use]
    pub fn without_continuity(self) -> Self {
        match self {
            Part::Text(mut part) => {
                part.continuity = None;
                Part::Text(part)
            }
            Part::Reasoning(mut part) => {
                part.continuity = None;
                Part::Reasoning(part)
            }
            Part::ToolCall(mut part) => {
                part.continuity = None;
                Part::ToolCall(part)
            }
            Part::ProviderToolCall(mut part) => {
                part.continuity = None;
                Part::ProviderToolCall(part)
            }
            Part::ProviderToolResult(mut part) => {
                part.continuity = None;
                Part::ProviderToolResult(part)
            }
            Part::Refusal(part) => Part::Refusal(part),
            Part::ToolResult(part) => Part::ToolResult(part),
            Part::Media(part) => Part::Media(part),
            Part::Extension(part) => Part::Extension(part),
        }
    }

    /// Maps every inline media source through `f`, used when the engine
    /// externalizes bytes above the inline threshold.
    ///
    /// # Errors
    ///
    /// Propagates any error returned by `f`.
    pub fn map_inline_media(
        self,
        mut f: impl FnMut(MediaPart) -> Result<MediaPart, crate::Error>,
    ) -> Result<Self, crate::Error> {
        match self {
            Part::Media(media) if matches!(media.source, MediaSource::Inline(_)) => {
                f(media).map(Part::Media)
            }
            other => Ok(other),
        }
    }
}
