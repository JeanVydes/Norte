//! What a `ConverseStream` frame carries, as typed structures.
//!
//! The event's name is not in the payload: it is the `:event-type` header of
//! the frame, so the decoder matches on it and reads the payload as the shape
//! that name promises. A payload that does not fit its shape is a decode error,
//! never a silently ignored event.

use serde::Deserialize;
use serde_json::Value;

/// One frame's payload, tagged by the event name the framing carried.
#[derive(Clone, Debug)]
pub(crate) enum Event {
    /// The message opened. Its payload is read and validated, and carries
    /// nothing the neutral stream needs.
    MessageStart,
    ContentBlockStart(ContentBlockStart),
    ContentBlockDelta(ContentBlockDelta),
    ContentBlockStop(ContentBlockStop),
    MessageStop(MessageStop),
    Metadata(Metadata),
}

/// The start of one assistant message.
///
/// The role is the only field the event carries, and the wire always says
/// `assistant`: a response is the model's turn. It is read to validate the
/// payload, and the decoder needs nothing from it.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct MessageStart {
    #[serde(default)]
    pub role: Option<String>,
}

impl MessageStart {
    /// The role the provider sent, whatever it was.
    pub(crate) fn role(&self) -> Option<&str> {
        self.role.as_deref()
    }
}

/// The start of one content block.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContentBlockStart {
    pub content_block_index: u32,
    pub start: BlockStart,
}

/// What a new block is, as its one member says.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BlockStart {
    #[serde(default)]
    pub tool_use: Option<ToolUseStart>,
}

/// The vendor identity of a tool call that just started.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolUseStart {
    pub tool_use_id: String,
    pub name: String,
}

/// One delta of an open block.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContentBlockDelta {
    pub content_block_index: u32,
    pub delta: Delta,
}

/// What arrived, as its one member says.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Delta {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub tool_use: Option<ToolUseDelta>,
    #[serde(default)]
    pub reasoning_content: Option<ReasoningDelta>,
    #[serde(default)]
    pub citation: Option<Value>,
}

/// A fragment of a tool call's arguments, still a string.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ToolUseDelta {
    pub input: String,
}

/// A fragment of reasoning: its text, its signature or the redacted bytes.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReasoningDelta {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub redacted_content: Option<String>,
}

/// The end of one block.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContentBlockStop {
    pub content_block_index: u32,
}

/// The end of the message, with why it stopped.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MessageStop {
    pub stop_reason: String,
}

/// Usage and metrics, which follow the end of the message.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Metadata {
    #[serde(default)]
    pub usage: Option<Value>,
    #[serde(default)]
    pub metrics: Option<Value>,
}

impl Event {
    /// Whether the event carries new content, which may not follow
    /// `messageStop`.
    pub(crate) fn carries_content(&self) -> bool {
        matches!(
            self,
            Self::ContentBlockStart(_) | Self::ContentBlockDelta(_) | Self::ContentBlockStop(_)
        )
    }
}
