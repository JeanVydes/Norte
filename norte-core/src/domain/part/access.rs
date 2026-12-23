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

    /// Whether this part or any nested `ToolResult` part carries a continuity
    /// token.
    #[must_use]
    pub fn has_continuity(&self) -> bool {
        let mut stack = vec![self];
        while let Some(part) = stack.pop() {
            if part.continuity().is_some() {
                return true;
            }
            if let Part::ToolResult(result) = part {
                stack.extend(result.parts.iter());
            }
        }
        false
    }

    /// Visits every continuity token carried by this part and any nested
    /// `ToolResult` parts in pre-order, enforcing explicit depth and part
    /// traversal bounds.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::InvalidInput`] if nesting exceeds `max_depth`
    /// or total visited parts exceed `max_parts`, or propagates any error from
    /// `visit`.
    pub fn try_visit_continuity<'a>(
        &'a self,
        max_depth: usize,
        max_parts: usize,
        visited_parts: &mut usize,
        visit: &mut impl FnMut(&'a ContinuityToken) -> Result<(), crate::Error>,
    ) -> Result<(), crate::Error> {
        let mut stack = vec![(self, 0_usize)];
        while let Some((part, depth)) = stack.pop() {
            if depth > max_depth {
                return Err(crate::Error::InvalidInput(
                    "nested tool result parts exceed continuity traversal depth".to_owned(),
                ));
            }
            *visited_parts = visited_parts.saturating_add(1);
            if *visited_parts > max_parts {
                return Err(crate::Error::InvalidInput(
                    "parts exceed continuity traversal bound".to_owned(),
                ));
            }
            if let Some(token) = part.continuity() {
                visit(token)?;
            }
            if let Part::ToolResult(result) = part {
                let next_depth = depth.saturating_add(1);
                for nested in result.parts.iter().rev() {
                    stack.push((nested, next_depth));
                }
            }
        }
        Ok(())
    }

    /// The same part with its continuity tokens removed, including any tokens
    /// carried by nested `ToolResult` parts, used when an adapter or host
    /// decides the tokens cannot be replayed.
    #[must_use]
    pub fn without_continuity(mut self) -> Self {
        let mut stack = vec![&mut self];
        while let Some(part) = stack.pop() {
            match part {
                Part::Text(text) => text.continuity = None,
                Part::Reasoning(reasoning) => reasoning.continuity = None,
                Part::ToolCall(call) => call.continuity = None,
                Part::ProviderToolCall(call) => call.continuity = None,
                Part::ProviderToolResult(result) => result.continuity = None,
                Part::ToolResult(result) => stack.extend(result.parts.iter_mut()),
                Part::Refusal(_) | Part::Media(_) | Part::Extension(_) => {}
            }
        }
        self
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
