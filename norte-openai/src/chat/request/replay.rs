//! Replaying a previous assistant turn's reasoning into the next request.
//!
//! Two questions are kept apart. Whether this message's reasoning must be sent
//! is the wire's policy ([`ReasoningReplay`], read here per message). What is
//! sent is the shape the wire reads ([`ReasoningFormat`]): the text under the
//! field it names, or the vendor blocks themselves, which are the only place an
//! id and a signature survive.
//!
//! Reasoning is replayed whether or not it carries a continuity token: a wire
//! that wants its reasoning back accepts plain text too, and filtering on the
//! token would drop exactly the textual reasoning such a wire asks for.

use norte_core::Message;
use norte_http::{Quirk, Quirks, ReasoningFormat, ReasoningReplay};
use serde_json::Value;

use super::super::types::Reasoning;
use crate::continuity::OpenAiContinuity;

/// The reasoning of `message` to send, if the wire's policy asks for it.
pub(super) fn assistant_reasoning(
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    message: &Message,
) -> Option<Reasoning> {
    let format = quirks.iter().find_map(|quirk| match quirk {
        Quirk::ReasoningFormat(format) => Some(format.clone()),
        _ => None,
    })?;
    if !must_replay(quirks, message) {
        return None;
    }
    let parts: Vec<&norte_core::ReasoningPart> = message.reasoning();
    match format {
        ReasoningFormat::Field { name } => {
            let text: String = parts.iter().map(|part| part.text.as_str()).collect();
            (!text.is_empty()).then_some(Reasoning::Text { field: name, text })
        }
        ReasoningFormat::Structured { field } => {
            let blocks: Vec<Value> = parts
                .iter()
                .filter_map(|part| part.continuity.as_ref())
                .filter_map(|token| continuity.decode(token).ok())
                .collect();
            (!blocks.is_empty()).then_some(Reasoning::Blocks { field, blocks })
        }
        // The text format carries reasoning in a field of its own; these two
        // carry it inside the content, which the assistant message already
        // holds, so replaying it again would duplicate it.
        ReasoningFormat::InlineTags { .. } | ReasoningFormat::ContentBlocks { .. } => None,
    }
}

/// Whether this message's reasoning is replayed, by the rule the wire declares.
///
/// The rule is about the message that owns the reasoning, not about the
/// conversation: a turn with tool calls replays its own reasoning, and a plain
/// assistant turn does not, even if some other turn called a tool.
fn must_replay(quirks: &Quirks, message: &Message) -> bool {
    let policy = quirks.iter().find_map(|quirk| match quirk {
        Quirk::ReasoningReplay(policy) => Some(*policy),
        _ => None,
    });
    match policy {
        // No policy declared: the wire's own reference behavior, which is to
        // not replay (reasoning is output).
        None | Some(ReasoningReplay::Never) => false,
        Some(
            ReasoningReplay::ToolCallTurns
            | ReasoningReplay::CurrentTurn
            | ReasoningReplay::AllAssistantTurnsWhenToolsPresent,
        ) => message.has_tool_calls(),
        Some(ReasoningReplay::AllAssistantTurns) => true,
    }
}
