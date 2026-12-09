//! What counts as a chunk, and how a finish reason is spelled.
//!
//! The convention defines a chunk as a decoded provider event carrying new,
//! non-empty output, and says chunk boundaries follow provider events rather
//! than tokens, TCP reads or HTTP frames. So the test is on the event's kind and
//! its content, never on how much text it happens to carry.

use norte_core::{FinishReason, StreamEvent};

/// Whether an event is a chunk by the convention's definition.
pub(super) fn is_chunk(event: &StreamEvent) -> bool {
    match event {
        StreamEvent::TextDelta { text, .. }
        | StreamEvent::ReasoningDelta { text, .. }
        | StreamEvent::RefusalDelta { text, .. } => !text.is_empty(),
        StreamEvent::ToolCallDelta { arguments, .. } => !arguments.is_empty(),
        StreamEvent::MediaChunk { bytes, .. } => !bytes.is_empty(),
        StreamEvent::Part { .. }
        | StreamEvent::ProviderToolCall { .. }
        | StreamEvent::ProviderToolResult { .. } => true,
        _ => false,
    }
}

/// The convention's spelling of a finish reason.
pub(super) fn reason_name(reason: &FinishReason) -> String {
    match reason {
        FinishReason::Stop => "stop".to_owned(),
        FinishReason::ToolCalls => "tool_calls".to_owned(),
        FinishReason::Length => "length".to_owned(),
        FinishReason::ContentFilter => "content_filter".to_owned(),
        FinishReason::Refusal => "refusal".to_owned(),
        FinishReason::Cancelled => "cancelled".to_owned(),
        FinishReason::Other(name) => name.clone(),
        _ => "other".to_owned(),
    }
}
