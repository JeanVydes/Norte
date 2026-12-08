//! The neutral conversation as this wire's `messages` array.
//!
//! One message of the neutral history becomes one or more wire messages: an
//! instruction is a `system` message, an assistant turn carries its text,
//! refusals, audio reference and tool calls, and a tool result is its own
//! `tool` message keyed by the vendor id of the call it answers.

use std::collections::BTreeMap;

use norte_core::{CallId, Message, ModelRef, Part, Result, Role, ToolResultPart};
use norte_http::{Quirk, Quirks};
use serde_json::Value;

use super::super::AUDIO_ID_KEY;
use super::super::types::{
    AudioReference, CalledFunction, ChatMessage, Content, ContentBlock, Message as WireMessage,
    RoleName, ToolCallItem, ToolCallKind,
};
use super::calls::{CallIndex, call_index, material, nested, vendor_call};
use super::media::media_block;
use crate::continuity::OpenAiContinuity;

/// Renders the neutral conversation as the wire's message array.
///
/// Most local chat templates accept a single system message at position 0,
/// while the neutral conversation may carry several instructions. Coalesce the
/// leading run; a mid-run instruction keeps its own system message, which the
/// reference wire does accept.
///
/// # Errors
///
/// Returns a capability error when a message cannot be expressed on the chat
/// wire, such as media inside a tool result.
pub(super) fn build(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    messages: &[Message],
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
        push(&calls, &names, model, quirks, message, &mut out)?;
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
    })
}

fn push(
    calls: &CallIndex,
    names: &BTreeMap<CallId, String>,
    model: &ModelRef,
    quirks: &Quirks,
    message: &Message,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    match message.role {
        Role::Assistant => push_assistant(calls, quirks, message, out),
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

fn push_assistant(
    calls: &CallIndex,
    quirks: &Quirks,
    message: &Message,
    out: &mut Vec<WireMessage>,
) {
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
    out.push(WireMessage::Chat(ChatMessage {
        role: RoleName::Assistant,
        content,
        refusal: (!refusal.is_empty()).then_some(refusal),
        audio: assistant_audio_id(message).map(|id| AudioReference { id: id.to_owned() }),
        tool_calls,
        tool_call_id: None,
        name: None,
    }));
}

/// The vendor id of a previous audio response, replayed by reference.
fn assistant_audio_id(message: &Message) -> Option<&str> {
    message.parts.iter().find_map(|part| match part {
        Part::Media(media) => media
            .metadata
            .extension
            .get(AUDIO_ID_KEY)
            .and_then(Value::as_str),
        _ => None,
    })
}

fn assistant_tool_calls(
    calls: &CallIndex,
    message: &Message,
    quirks: &Quirks,
) -> Vec<ToolCallItem> {
    // Where the vendor keeps opaque material of a call, when it keeps any.
    let path = quirks.iter().find_map(|quirk| match quirk {
        Quirk::ToolCallContinuityField { path } => Some(path.as_str()),
        _ => None,
    });
    message
        .parts
        .iter()
        .filter_map(Part::as_tool_call)
        .map(|call| {
            let mut item = ToolCallItem {
                id: vendor_call(calls, call.call_id),
                kind: ToolCallKind::Function,
                function: CalledFunction {
                    name: call.name.to_string(),
                    arguments: super::tools::arguments(quirks, &call.arguments),
                },
                extra: None,
            };
            if let Some(path) = path {
                if let Some(value) = material(calls, call.call_id, path) {
                    item.extra = nested(path, value);
                }
            }
            item
        })
        .collect()
}

/// The tool name of each call, by its neutral id, for a wire that repeats the
/// name on the result.
///
/// The call lives in an earlier assistant turn than the result that answers it,
/// so the index is built once over the whole conversation, not per message.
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
        }));
    }
    Ok(())
}

fn tool_content(model: &ModelRef, result: &ToolResultPart) -> Result<String> {
    if result.parts.iter().any(|part| part.as_media().is_some()) {
        // A tool message on this wire carries text only. Refusing is the
        // Section 12 rule: a feature the wire cannot express is a typed error,
        // never a silent omission.
        return Err(norte_core::Error::Capability {
            model: model.clone(),
            feature: "media in a tool result on the chat completions wire".to_owned(),
        });
    }
    let carries_text = result.parts.iter().any(|part| part.as_text().is_some());
    // Text is authoritative (FR-TOOL-BASH-3): the host renders the text the
    // model reads, so structured data only answers for a result that carries no
    // text at all.
    if !carries_text {
        if let Some(structured) = &result.structured {
            return Ok(structured.to_string());
        }
    }
    Ok(result.parts.iter().filter_map(Part::as_text).collect())
}

fn user_content(message: &Message, quirks: &Quirks) -> Result<Content> {
    let has_media = message.parts.iter().any(|part| part.as_media().is_some());
    if !has_media {
        return Ok(Content::Text(
            message.parts.iter().filter_map(Part::as_text).collect(),
        ));
    }
    let mut blocks = Vec::new();
    for part in &message.parts {
        match part {
            Part::Text(text) => blocks.push(ContentBlock::Text {
                text: text.text.clone(),
            }),
            Part::Refusal(refusal) => blocks.push(ContentBlock::Text {
                text: refusal.text.clone(),
            }),
            Part::Media(media) => blocks.push(media_block(media, quirks)?),
            _ => {}
        }
    }
    Ok(Content::Blocks(blocks))
}
