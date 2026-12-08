//! What a `ConverseStream` frame carries, as typed structures.
//!
//! The event's name is not in the payload: it is the `:event-type` header of
//! the frame, so the decoder matches on it and reads the payload as the shape
//! that name promises. A payload that does not fit its shape is a decode error,
//! never a silently ignored event.

use serde::Deserialize;
use serde_json::Value;

mod blocks;

pub(crate) use blocks::{ContentBlockStart, Delta, Member, ReasoningDelta, ToolUseStart};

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

/// One delta of an open block.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContentBlockDelta {
    pub content_block_index: u32,
    pub delta: Delta,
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
