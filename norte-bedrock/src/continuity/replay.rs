//! Whether a token of this wire may be replayed into a target model.
//!
//! Two questions, answered separately: may this material go to that model at
//! all (the token's scope), and does this conversation need it back (the wire's
//! replay rule). A signature one model produced is not accepted by another, so
//! the scope decides first and a replay rule cannot make it compatible.

use std::collections::BTreeSet;

use norte_core::{ContinuityToken, Message, ModelRef, Part, ReplayDecision};

/// Why a token is refused when a tool turn is still open.
const PENDING_REASON: &str =
    "cannot replay vendor continuity across models while a tool result is pending";

/// Why a token is refused when the wire needs reasoning the target cannot take.
const REQUIRED_REASON: &str =
    "the wire needs this reasoning back and the target model cannot accept it";

/// What to do with `token` when replaying `history` into `target`.
pub(super) fn decide(
    family: &str,
    replay: Option<norte_http::ReasoningReplay>,
    target: &ModelRef,
    history: &[Message],
    token: &ContinuityToken,
) -> ReplayDecision {
    if token.family.as_str() != family {
        return ReplayDecision::Drop;
    }
    match ReplayDecision::default_for(target, token) {
        ReplayDecision::Replay => ReplayDecision::Replay,
        _ if mid_tool_loop(history) => ReplayDecision::Block(PENDING_REASON.to_owned()),
        _ if wants(history, replay) => ReplayDecision::Block(REQUIRED_REASON.to_owned()),
        _ => ReplayDecision::Drop,
    }
}

/// Whether the conversation is between a call and its result.
fn mid_tool_loop(history: &[Message]) -> bool {
    let mut called = BTreeSet::new();
    let mut answered = BTreeSet::new();
    for message in history {
        for part in &message.parts {
            match part {
                Part::ToolCall(call) => {
                    called.insert(call.call_id);
                }
                Part::ToolResult(result) => {
                    answered.insert(result.call_id);
                }
                _ => {}
            }
        }
    }
    called.difference(&answered).next().is_some() || answered.difference(&called).next().is_some()
}

/// Whether the wire's own rule asks for the reasoning of this history back.
fn wants(history: &[Message], replay: Option<norte_http::ReasoningReplay>) -> bool {
    use norte_http::ReasoningReplay;
    let last = history.last();
    match replay {
        None | Some(ReasoningReplay::Never) => false,
        Some(ReasoningReplay::ToolCallTurns) => last.is_some_and(Message::has_tool_calls),
        Some(ReasoningReplay::CurrentTurn) => last.is_some_and(|message| {
            message
                .parts
                .iter()
                .any(|part| matches!(part, Part::Reasoning(_)))
        }),
        // Both rules cover every assistant turn: whether the request has tools
        // changes which turns are sent for a wire that reads the tools, and the
        // history here is already the turns the host chose to keep.
        Some(
            ReasoningReplay::AllAssistantTurns | ReasoningReplay::AllAssistantTurnsWhenToolsPresent,
        ) => true,
    }
}
