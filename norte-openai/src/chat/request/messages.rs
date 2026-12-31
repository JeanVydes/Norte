//! The neutral conversation as this wire's `messages` array.
//!
//! One message of the neutral history becomes one or more wire messages: an
//! instruction is a `system` message, an assistant turn carries its text,
//! refusals, audio reference and tool calls, and a tool result is its own
//! `tool` message keyed by the vendor id of the call it answers.

use std::collections::BTreeMap;

use norte_core::{CallId, Message, ModelRef, Part, Result, Role, ToolResultPart};
use norte_http::{Quirk, Quirks};

use super::super::types::{
    AudioReference, ChatMessage, Content, ContentBlock, Message as WireMessage, RoleName,
};
use super::calls::{CallIndex, call_index, vendor_call};
use super::calls_items::{assistant_audio_id, assistant_tool_calls};
use super::media::media_block;
use super::replay::assistant_reasoning;
use crate::continuity::OpenAiContinuity;

/// Renders the neutral conversation as the wire's message array.
///
/// # Errors
/// Returns a capability error when a message cannot be expressed on the chat wire.
pub(super) fn build(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    messages: &[Message],
    replay_reasoning: bool,
) -> Result<Vec<WireMessage>> {
    let calls = call_index(continuity, messages);
    let names = call_names(messages);
    let mut out = Vec::new();
    let instructions = messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count();
    let (leading, rest) = messages.split_at(instructions.min(messages.len()));
    if instructions > 0 {
        let text = leading
            .iter()
            .map(Message::text)
            .collect::<Vec<_>>()
            .join("\n\n");
        if !text.is_empty() {
            out.push(system(text));
        }
    }
    for message in rest {
        push(
            &calls,
            &names,
            model,
            quirks,
            continuity,
            rest,
            replay_reasoning,
            message,
            &mut out,
        )?;
    }
    Ok(out)
}

fn system(text: String) -> WireMessage {
    WireMessage::Chat(ChatMessage {
        role: RoleName::System,
        content: Content::Text(text),
        refusal: None,
        audio: None,
        tool_calls: Vec::new(),
        tool_call_id: None,
        name: None,
        reasoning: None,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal wire encoder passes model, history, and reasoning request"
)]
fn push(
    calls: &CallIndex,
    names: &BTreeMap<CallId, String>,
    model: &ModelRef,
    quirks: &Quirks,
    continuity: &OpenAiContinuity,
    history: &[Message],
    replay_reasoning: bool,
    message: &Message,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    match message.role {
        Role::Assistant => push_assistant(
            calls,
            model,
            quirks,
            continuity,
            history,
            replay_reasoning,
            message,
            out,
        )?,
        Role::Tool => push_tool_results(calls, names, model, quirks, message, out)?,
        role => push_user(calls, names, model, quirks, role, message, out)?,
    }
    Ok(())
}

fn push_user(
    calls: &CallIndex,
    names: &BTreeMap<CallId, String>,
    model: &ModelRef,
    quirks: &Quirks,
    role: Role,
    message: &Message,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    out.push(WireMessage::Chat(ChatMessage {
        role: chat_role(role),
        content: user_content(message, quirks)?,
        refusal: None,
        audio: None,
        tool_calls: Vec::new(),
        tool_call_id: None,
        name: None,
        reasoning: None,
    }));
    push_tool_results(calls, names, model, quirks, message, out)
}

/// The Chat Completions role policy (FR-ROLE-2).
///
/// `System` and `Developer` both map to the wire `system` role. The builder
/// coalesces the leading run into one message, which local templates require;
/// a mid-run instruction update stays a `system` message in sequence.
///
/// The wire has no `developer` role at all, so [`Quirk::NoDeveloperRole`] is
/// nothing this adapter could change: it is refused at construction rather than
/// accepted as a promise it does not keep.
fn chat_role(role: Role) -> RoleName {
    match role {
        Role::System | Role::Developer => RoleName::System,
        _ => RoleName::User,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal wire encoder passes model, history, and reasoning request"
)]
fn push_assistant(
    calls: &CallIndex,
    model: &ModelRef,
    quirks: &Quirks,
    continuity: &OpenAiContinuity,
    history: &[Message],
    replay_reasoning: bool,
    message: &Message,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    let text = message.text();
    let tool_calls = assistant_tool_calls(calls, message, quirks);
    let refusal: String = message
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::Refusal(refusal) => Some(refusal.text.as_str()),
            _ => None,
        })
        .collect();
    // A wire that rejects an empty assistant turn still needs the tool calls:
    // the content becomes an empty string, which is a content the field accepts.
    let content = if text.is_empty() && !tool_calls.is_empty() {
        if quirks.contains(&Quirk::AssistantContentRequired) {
            Content::Text(String::new())
        } else {
            Content::None
        }
    } else {
        Content::Text(text)
    };
    let reasoning = assistant_reasoning(
        model,
        continuity,
        quirks,
        history,
        replay_reasoning,
        message,
    )?;
    out.push(WireMessage::Chat(ChatMessage {
        role: RoleName::Assistant,
        content,
        refusal: (!refusal.is_empty()).then_some(refusal),
        audio: assistant_audio_id(message).map(|id| AudioReference { id: id.to_owned() }),
        tool_calls,
        tool_call_id: None,
        name: None,
        reasoning,
    }));
    Ok(())
}

/// The tool name of each call, keyed by its neutral id.
pub(super) fn call_names(messages: &[Message]) -> BTreeMap<CallId, String> {
    messages
        .iter()
        .flat_map(|message| message.tool_calls())
        .map(|call| (call.call_id, call.name.to_string()))
        .collect()
}

fn push_tool_results(
    calls: &CallIndex,
    names: &BTreeMap<CallId, String>,
    model: &ModelRef,
    quirks: &Quirks,
    message: &Message,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    for result in message.tool_results() {
        // A wire that requires the tool's name on the result gets it: the call
        // it answers carries it, and the id is the key back to that call.
        let name = quirks
            .contains(&Quirk::ToolResultNameRequired)
            .then(|| names.get(&result.call_id).cloned())
            .flatten();
        out.push(WireMessage::Chat(ChatMessage {
            role: RoleName::Tool,
            content: Content::Text(tool_content(model, result)?),
            refusal: None,
            audio: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(vendor_call(calls, result.call_id)),
            name,
            reasoning: None,
        }));
    }
    Ok(())
}

fn visible_text(part: &Part) -> Option<&str> {
    match part {
        Part::Text(t) => Some(t.text.as_str()),
        Part::Refusal(r) => Some(r.text.as_str()),
        _ => None,
    }
}

fn tool_content(model: &ModelRef, result: &ToolResultPart) -> Result<String> {
    if result.parts.iter().any(|part| part.as_media().is_some()) {
        return Err(norte_core::Error::Capability {
            model: model.clone(),
            feature: "media in a tool result on the chat completions wire".to_owned(),
        });
    }
    if !result.parts.iter().any(|part| visible_text(part).is_some()) {
        if let Some(structured) = &result.structured {
            return Ok(structured.to_string());
        }
    }
    Ok(result.parts.iter().filter_map(visible_text).collect())
}

fn user_content(message: &Message, quirks: &Quirks) -> Result<Content> {
    if !message.parts.iter().any(|part| part.as_media().is_some()) {
        return Ok(Content::Text(
            message.parts.iter().filter_map(visible_text).collect(),
        ));
    }
    let mut blocks = Vec::new();
    for part in &message.parts {
        match part {
            Part::Text(t) => blocks.push(ContentBlock::Text {
                text: t.text.clone(),
            }),
            Part::Refusal(r) => blocks.push(ContentBlock::Text {
                text: r.text.clone(),
            }),
            Part::Media(media) => blocks.push(media_block(media, quirks)?),
            _ => {}
        }
    }
    Ok(Content::Blocks(blocks))
}
