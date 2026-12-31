//! Replaying a previous assistant turn's reasoning into the next request.
//!
//! Two questions are kept apart. Whether this message's reasoning must be sent
//! is the wire's policy ([`ReasoningReplay`], read here per message). What is
//! sent is the shape the wire reads ([`ReasoningFormat`]): the text under the
//! field it names, or the vendor blocks themselves, which are the only place an
//! id and a signature survive.

use norte_core::{
    ContinuityAdapter, Error, Message, ModelRef, ReasoningVisibility, ReplayDecision, Result,
};
use norte_http::{Quirk, Quirks, ReasoningFormat, ReasoningReplay};
use serde_json::Value;

use super::super::types::Reasoning;
use crate::continuity::OpenAiContinuity;

/// The reasoning of `message` to send, if the wire's policy and target model allow it.
///
/// # Errors
///
/// Returns [`Error::ContinuityBlocked`] when the adapter blocks replaying a
/// structured continuity token (e.g. cross-model mid-tool-loop).
pub(super) fn assistant_reasoning(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    history: &[Message],
    replay_reasoning: bool,
    message: &Message,
) -> Result<Option<Reasoning>> {
    if !replay_reasoning {
        return Ok(None);
    }
    let Some(format) = quirks.iter().find_map(|quirk| match quirk {
        Quirk::ReasoningFormat(format) => Some(format.clone()),
        _ => None,
    }) else {
        return Ok(None);
    };
    if !must_replay(quirks, message) {
        return Ok(None);
    }
    let parts: Vec<&norte_core::ReasoningPart> = message.reasoning();
    match format {
        ReasoningFormat::Field { name } => {
            // Only replay full chain-of-thought belonging to the target model
            // (or untagged origin). Never inject Summary, Redacted, or
            // foreign-model text as raw `reasoning_content`.
            let origin_matches = message
                .origin
                .as_ref()
                .is_none_or(|origin| origin.model == *model);
            if !origin_matches {
                return Ok(None);
            }
            let text: String = parts
                .iter()
                .filter(|part| part.visibility == ReasoningVisibility::Full)
                .map(|part| part.text.as_str())
                .collect();
            Ok((!text.is_empty()).then_some(Reasoning::Text { field: name, text }))
        }
        ReasoningFormat::Structured { field } => {
            let mut blocks: Vec<Value> = Vec::new();
            for part in parts {
                let Some(token) = part.continuity.as_ref() else {
                    continue;
                };
                match continuity.replay(model, history, token) {
                    ReplayDecision::Replay => blocks.push(continuity.decode(token)?),
                    ReplayDecision::Drop => {}
                    ReplayDecision::Block(reason) => return Err(Error::ContinuityBlocked(reason)),
                    _ => {
                        return Err(Error::ContinuityBlocked(
                            "openai chat continuity: unsupported replay decision".to_owned(),
                        ));
                    }
                }
            }
            Ok((!blocks.is_empty()).then_some(Reasoning::Blocks { field, blocks }))
        }
        // The text format carries reasoning in a field of its own; these two
        // carry it inside the content, which the assistant message already
        // holds, so replaying it again would duplicate it.
        ReasoningFormat::InlineTags { .. } | ReasoningFormat::ContentBlocks { .. } => Ok(None),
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
