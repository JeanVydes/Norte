use serde::{Deserialize, Serialize};

use crate::domain::media::MediaPart;
use crate::domain::part::{Part, ReasoningPart, TextPart, ToolCallPart, ToolResultPart};
use crate::domain::role::Role;
use crate::id::{Digest, GenerationId, ModelRef};

pub use crate::domain::usage::{Usage, VendorUsage};

/// Canonical reason a generation stopped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FinishReason {
    /// The model finished its answer.
    Stop,
    /// The model asked for tool calls.
    ToolCalls,
    /// The output hit the token limit.
    Length,
    /// The provider's content filter stopped it.
    ContentFilter,
    /// The model refused.
    Refusal,
    /// The caller cancelled.
    Cancelled,
    /// A reason with no neutral name.
    Other(String),
}

/// Whether a message is whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MessageStatus {
    /// Whole.
    Complete,
    /// Cut short by a cancellation or a failure.
    Interrupted,
    /// Cut short by a limit.
    Truncated,
}

/// Whether a message participates in the provider's cached prompt prefix.
///
/// `Critical` is the default. `Ephemeral` messages (live run ids, volatile tool
/// scratch, transient hints) are materialized strictly after every critical
/// message so they never shift the cached prefix. Marking a message ephemeral is
/// an explicit, persisted host decision.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CacheClass {
    /// Part of the cached prefix.
    #[default]
    Critical,
    /// Materialized after the cached prefix.
    Ephemeral,
}

impl CacheClass {
    /// Whether the message is part of the cached prefix.
    #[must_use]
    pub fn is_critical(&self) -> bool {
        matches!(self, CacheClass::Critical)
    }

    /// Whether the message is materialized after the cached prefix.
    #[must_use]
    pub fn is_ephemeral(&self) -> bool {
        matches!(self, CacheClass::Ephemeral)
    }
}

/// Model-side provenance of an assistant message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MessageOrigin {
    /// The model that produced the message.
    pub model: ModelRef,
    /// The generation this message came from.
    pub generation: GenerationId,
    /// Why the model stopped.
    pub finish_reason: FinishReason,
    /// What the request cost in tokens, as the provider reported it.
    pub usage: Usage,
    /// Whether the message is whole.
    pub status: MessageStatus,
    /// A content hash of the request that produced it, when one was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_digest: Option<Digest>,
}

impl MessageOrigin {
    /// The provenance of a message the given model produced, with no request
    /// digest recorded.
    ///
    /// The type is `#[non_exhaustive]`, so this is how a host outside the core
    /// builds one: fields may be added later without breaking a caller
    /// that spells out only what it knows.
    #[must_use]
    pub fn new(
        model: ModelRef,
        generation: GenerationId,
        finish_reason: FinishReason,
        usage: Usage,
        status: MessageStatus,
    ) -> Self {
        Self {
            model,
            generation,
            finish_reason,
            usage,
            status,
            request_digest: None,
        }
    }

    /// The same origin with the digest of the request that produced it.
    #[must_use]
    pub fn with_digest(mut self, request_digest: Digest) -> Self {
        self.request_digest = Some(request_digest);
        self
    }
}

/// One turn of a conversation: a semantic role, an ordered list of parts and,
/// for assistant messages, the model-side origin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// Who spoke.
    pub role: Role,
    /// The ordered content.
    #[serde(default)]
    pub parts: Vec<Part>,
    /// The model-side provenance, for assistant messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<MessageOrigin>,
    /// Whether the message participates in the cached prefix.
    #[serde(default, skip_serializing_if = "CacheClass::is_critical")]
    pub cache: CacheClass,
}

impl Message {
    /// A message with the given role and parts.
    #[must_use]
    pub fn new(role: Role, parts: Vec<Part>) -> Self {
        Self {
            role,
            parts,
            origin: None,
            cache: CacheClass::Critical,
        }
    }

    /// A user message carrying one text part.
    #[must_use]
    pub fn user(text: impl Into<String>) -> Self {
        Self::new(Role::User, vec![Part::Text(TextPart::new(text))])
    }

    /// An assistant message carrying one text part.
    #[must_use]
    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new(Role::Assistant, vec![Part::Text(TextPart::new(text))])
    }

    /// A system message carrying one text part.
    #[must_use]
    pub fn system(text: impl Into<String>) -> Self {
        Self::new(Role::System, vec![Part::Text(TextPart::new(text))])
    }

    /// A developer message carrying one text part.
    #[must_use]
    pub fn developer(text: impl Into<String>) -> Self {
        Self::new(Role::Developer, vec![Part::Text(TextPart::new(text))])
    }

    /// The single message that carries every result of an assistant turn, in
    /// call order.
    #[must_use]
    pub fn tool(results: Vec<ToolResultPart>) -> Self {
        Self::new(
            Role::Tool,
            results.into_iter().map(Part::ToolResult).collect(),
        )
    }

    /// Attaches the model-side provenance.
    #[must_use]
    pub fn with_origin(mut self, origin: MessageOrigin) -> Self {
        self.origin = Some(origin);
        self
    }

    /// Marks this message's cache class. The cache-critical default is kept
    /// unless the host explicitly opts a message out.
    #[must_use]
    pub fn with_cache(mut self, cache: CacheClass) -> Self {
        self.cache = cache;
        self
    }

    /// Whether the message is materialized after the cached prefix.
    #[must_use]
    pub fn is_ephemeral(&self) -> bool {
        self.cache.is_ephemeral()
    }

    /// Appends one part.
    #[must_use]
    pub fn push(mut self, part: Part) -> Self {
        self.parts.push(part);
        self
    }

    /// Concatenated text of every text part, in order.
    #[must_use]
    pub fn text(&self) -> String {
        self.parts
            .iter()
            .filter_map(|part| match part {
                Part::Text(text) => Some(text.text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Every reasoning part, in order.
    #[must_use]
    pub fn reasoning(&self) -> Vec<&ReasoningPart> {
        self.parts
            .iter()
            .filter_map(|part| match part {
                Part::Reasoning(reasoning) => Some(reasoning),
                _ => None,
            })
            .collect()
    }

    /// Every tool call, in order.
    #[must_use]
    pub fn tool_calls(&self) -> Vec<&ToolCallPart> {
        self.parts.iter().filter_map(Part::as_tool_call).collect()
    }

    /// Every tool result, in order.
    #[must_use]
    pub fn tool_results(&self) -> Vec<&ToolResultPart> {
        self.parts.iter().filter_map(Part::as_tool_result).collect()
    }

    /// Every media part, in order.
    #[must_use]
    pub fn media(&self) -> Vec<&MediaPart> {
        self.parts.iter().filter_map(Part::as_media).collect()
    }

    /// Whether the message asks for at least one tool call.
    #[must_use]
    pub fn has_tool_calls(&self) -> bool {
        self.parts.iter().any(|part| part.as_tool_call().is_some())
    }

    /// Why the model stopped, when the message has an origin.
    #[must_use]
    pub fn finish_reason(&self) -> Option<&FinishReason> {
        self.origin.as_ref().map(|origin| &origin.finish_reason)
    }
}

impl From<&str> for Message {
    fn from(text: &str) -> Self {
        Self::user(text)
    }
}

impl From<String> for Message {
    fn from(text: String) -> Self {
        Self::user(text)
    }
}

mod continuity;

#[cfg(test)]
mod tests;
