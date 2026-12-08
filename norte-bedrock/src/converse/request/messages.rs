//! How a message's parts become `Converse` content blocks, and where the
//! `system` field goes.
//!
//! The role policy is the wire's. `Converse` knows two roles inside `messages`:
//! an instruction is the top-level `system` field, and a tool result is content
//! of a *user* turn. A leading instruction becomes `system`; one that appears
//! mid-conversation is written as a user turn carrying its text, because moving
//! it to `system` would change when the model reads it.
//!
//! Messages are not merged: with signed reasoning in the history, the order and
//! the boundaries of the turns are what the signature covers.

use norte_core::{Message, ModelRef, Part, Result, Role};
use norte_http::{Quirk, Quirks};

use super::super::types::messages::{ContentBlock, Message as WireMessage, WireRole};
use super::super::types::request::{CachePoint, SystemContent};
use super::super::types::tools::{ToolResult, ToolResultContent, ToolResultStatus, ToolUse};
use super::calls::{CallIndex, vendor_call};
use super::media::media_block;
use super::reasoning::replay;
use crate::continuity::BedrockContinuity;

/// The leading instruction messages, which become the `system` field.
pub(super) fn system_messages(messages: &[Message]) -> &[Message] {
    let count = messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count();
    messages.get(..count).unwrap_or_default()
}

/// The `system` field: every leading instruction, in order, each with the
/// breakpoint its position asks for.
pub(super) fn system_blocks(
    messages: &[Message],
    boundaries: &[u32],
    ttl: Option<&str>,
) -> Vec<SystemContent> {
    let mut blocks = Vec::new();
    for (position, message) in messages.iter().enumerate() {
        for part in &message.parts {
            if let Some(text) = part.as_text() {
                blocks.push(SystemContent {
                    text: Some(text.to_owned()),
                    cache_point: None,
                });
            }
        }
        if boundary_at(boundaries, position) {
            blocks.push(SystemContent {
                text: None,
                cache_point: Some(CachePoint::new(ttl.map(ToOwned::to_owned))),
            });
        }
    }
    blocks
}

/// Whether `position` is the last message of a marked prefix.
fn boundary_at(boundaries: &[u32], position: usize) -> bool {
    let end = u32::try_from(position.saturating_add(1)).unwrap_or(u32::MAX);
    boundaries.contains(&end)
}

/// Every message after the leading instructions, as the wire's turns.
pub(super) fn build_messages(
    model: &ModelRef,
    continuity: &BedrockContinuity,
    calls: &CallIndex,
    messages: &[Message],
    boundaries: &Boundaries<'_>,
    quirks: &Quirks,
) -> Result<Vec<WireMessage>> {
    let mut out = Vec::new();
    for (position, message) in messages.iter().enumerate() {
        let mark = boundary_at(boundaries.ends, boundaries.offset.saturating_add(position));
        let mark = mark.then_some(Mark {
            ttl: boundaries.ttl,
        });
        push_message(model, continuity, calls, message, mark, quirks, &mut out)?;
    }
    Ok(out)
}

/// Where the cache breakpoints are, and what they carry.
///
/// The boundaries are positions in the whole conversation, so the offset is
/// how many leading messages were already written as `system`: a boundary is
/// placed on the message it ends, wherever that message was written.
#[derive(Clone, Copy, Debug)]
pub(super) struct Boundaries<'a> {
    pub ends: &'a [u32],
    pub offset: usize,
    pub ttl: Option<&'a str>,
}

/// A breakpoint placed on the last block of a message.
#[derive(Clone, Copy, Debug)]
struct Mark<'a> {
    ttl: Option<&'a str>,
}

fn push_message(
    model: &ModelRef,
    continuity: &BedrockContinuity,
    calls: &CallIndex,
    message: &Message,
    mark: Option<Mark<'_>>,
    quirks: &Quirks,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    let mut blocks = Vec::new();
    match message.role {
        Role::Assistant => {
            for part in &message.parts {
                push_assistant_part(model, continuity, calls, part, &mut blocks)?;
            }
        }
        _ => {
            for part in &message.parts {
                push_user_part(model, calls, part, quirks, &mut blocks)?;
            }
        }
    }
    if blocks.is_empty() {
        return Ok(());
    }
    if let Some(mark) = mark {
        blocks.push(ContentBlock::cache_point(mark.ttl.map(ToOwned::to_owned)));
    }
    out.push(WireMessage {
        role: if message.role == Role::Assistant {
            WireRole::Assistant
        } else {
            WireRole::User
        },
        content: blocks,
    });
    Ok(())
}

/// A part of an assistant turn: text, calls, media, and the reasoning the wire
/// makes it replay.
fn push_assistant_part(
    model: &ModelRef,
    continuity: &BedrockContinuity,
    calls: &CallIndex,
    part: &Part,
    blocks: &mut Vec<ContentBlock>,
) -> Result<()> {
    match part {
        Part::Reasoning(reasoning) => {
            if let Some(block) = replay(continuity, reasoning)? {
                blocks.push(block);
            }
        }
        Part::Text(text) => blocks.push(ContentBlock::text(&text.text)),
        Part::Refusal(refusal) => blocks.push(ContentBlock::text(&refusal.text)),
        Part::Media(media) => blocks.push(media_block(model, media)?),
        Part::ToolCall(call) => blocks.push(ContentBlock::tool_use(ToolUse {
            id: vendor_call(calls, call.call_id),
            name: call.name.to_string(),
            input: call.arguments.clone(),
        })),
        Part::Extension(extension) if extension.namespace.starts_with("bedrock") => {
            blocks.push(ContentBlock::Vendor(extension.data.clone()));
        }
        _ => {}
    }
    Ok(())
}

/// A part of a user turn: text, media, and the results of the calls the model
/// made.
fn push_user_part(
    model: &ModelRef,
    calls: &CallIndex,
    part: &Part,
    quirks: &Quirks,
    blocks: &mut Vec<ContentBlock>,
) -> Result<()> {
    match part {
        Part::Text(text) => blocks.push(ContentBlock::text(&text.text)),
        Part::Refusal(refusal) => blocks.push(ContentBlock::text(&refusal.text)),
        Part::Media(media) => blocks.push(media_block(model, media)?),
        Part::ToolResult(result) => {
            blocks.push(ContentBlock::tool_result(tool_result(
                model, calls, result, quirks,
            )?));
        }
        Part::Extension(extension) if extension.namespace.starts_with("bedrock") => {
            blocks.push(ContentBlock::Vendor(extension.data.clone()));
        }
        _ => {}
    }
    Ok(())
}

/// One tool result, naming the call by its vendor id and keeping its content.
fn tool_result(
    model: &ModelRef,
    calls: &CallIndex,
    result: &norte_core::ToolResultPart,
    quirks: &Quirks,
) -> Result<ToolResult> {
    let mut content = Vec::new();
    let mut carries_text = false;
    for part in &result.parts {
        match part {
            Part::Text(text) => {
                carries_text = true;
                content.push(ToolResultContent::Text(text.text.clone()));
            }
            Part::Refusal(refusal) => {
                carries_text = true;
                content.push(ToolResultContent::Text(refusal.text.clone()));
            }
            // A tool result on this wire carries text or JSON, not media: the
            // host has to place the media in the turn itself, so refusing says
            // so instead of dropping it.
            Part::Media(_) => {
                return Err(norte_core::Error::Capability {
                    model: model.clone(),
                    feature: "media in a tool result on the converse wire".to_owned(),
                });
            }
            _ => {}
        }
    }
    // Text is authoritative: the host renders what the model reads, so the
    // structured value only answers for a result with no text at all.
    if !carries_text {
        if let Some(structured) = &result.structured {
            content.push(ToolResultContent::Json(structured.clone()));
        }
    }
    if content.is_empty() {
        content.push(ToolResultContent::Text(String::new()));
    }
    // The status is a field some models reject: it is sent when the host
    // declares the wire accepts it, which is a quirk of the profile's.
    let status = match (accepts_status(quirks), result.is_error) {
        (true, true) => Some(ToolResultStatus::Error),
        (true, false) => Some(ToolResultStatus::Success),
        (false, _) => None,
    };
    Ok(ToolResult {
        id: vendor_call(calls, result.call_id),
        content,
        status,
    })
}

/// Whether the profile declares that this wire's models accept a tool result
/// status, which is a quirk of the wire and not a universal field.
fn accepts_status(quirks: &Quirks) -> bool {
    quirks
        .iter()
        .any(|quirk| matches!(quirk, Quirk::Host { name, .. } if name == "tool_result_status"))
}
