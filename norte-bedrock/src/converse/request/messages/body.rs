//! How a message's parts become `Converse` content blocks, and where the
//! `system` field goes.
//!
//! The role policy is the wire's. `Converse` knows two roles inside `messages`:
//! an instruction is the top-level `system` field, and a tool result is content
//! of a *user* turn. Only leading instructions become `system`: an instruction
//! that appears later in the conversation has no field of its own, and writing
//! it as a user turn would change what it is (a user turn is the person
//! speaking, an instruction is the system's). It is refused instead, because no
//! neutral transformation is authorized to rewrite it, and moving it to
//! `system` would change *when* the model reads it, which signed reasoning
//! makes worse, not better.
//!
//! Messages are not merged: with signed reasoning in the history, the order and
//! the boundaries of the turns are what the signature covers.

use norte_core::{Error, Message, ModelRef, Part, Result, Role};
use norte_http::{Quirk, Quirks};

use super::super::calls::CallIndex;
use super::super::media::media_block;
use super::super::reasoning::replay;
use crate::continuity::BedrockContinuity;
use crate::converse::types::messages::{ContentBlock, Message as WireMessage, WireRole};
use crate::converse::types::request::{CachePoint, SystemContent};

/// The leading instruction messages, which become the `system` field.
pub(crate) fn system_messages(messages: &[Message]) -> &[Message] {
    let count = messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count();
    messages.get(..count).unwrap_or_default()
}

/// Refuses an instruction after the conversation started.
///
/// `Converse` has one `system` field for the whole request, so a later
/// instruction can only be written as a user turn (changing its meaning) or
/// moved into `system` (changing when it is read). Neither is what the host
/// asked for, so it is an error that names the position.
///
/// # Errors
///
/// Returns a capability error at the first instruction after a non-instruction.
pub(crate) fn check_instruction_order(model: &ModelRef, messages: &[Message]) -> Result<()> {
    let leading = system_messages(messages).len();
    if let Some(offset) = messages
        .get(leading..)
        .unwrap_or_default()
        .iter()
        .position(|message| message.role.is_instruction())
    {
        return Err(Error::Capability {
            model: model.clone(),
            feature: format!(
                "an instruction at message {} on the converse wire, which has one `system` field",
                leading.saturating_add(offset)
            ),
        });
    }
    Ok(())
}

/// The `system` field: every leading instruction, in order, each with the
/// breakpoint its position asks for.
pub(crate) fn system_blocks(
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
        if boundary_at(boundaries, position)
            && blocks.last().is_some_and(|block| block.text.is_some())
        {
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
pub(crate) fn build_messages(
    model: &ModelRef,
    continuity: &BedrockContinuity,
    calls: &CallIndex,
    history: &[Message],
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
        push_message(
            model, continuity, calls, history, message, mark, quirks, &mut out,
        )?;
    }
    Ok(out)
}

/// Where the cache breakpoints are, and what they carry.
///
/// The boundaries are positions in the whole conversation, so the offset is
/// how many leading messages were already written as `system`: a boundary is
/// placed on the message it ends, wherever that message was written.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Boundaries<'a> {
    pub ends: &'a [u32],
    pub offset: usize,
    pub ttl: Option<&'a str>,
}

/// A breakpoint placed on the last block of a message.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark<'a> {
    ttl: Option<&'a str>,
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal wire-message encoder passes explicit borrowed request context"
)]
fn push_message(
    model: &ModelRef,
    continuity: &BedrockContinuity,
    calls: &CallIndex,
    history: &[Message],
    message: &Message,
    mark: Option<Mark<'_>>,
    quirks: &Quirks,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    let mut blocks = Vec::new();
    match message.role {
        Role::Assistant => {
            for part in &message.parts {
                push_assistant_part(model, continuity, calls, history, part, &mut blocks)?;
            }
        }
        // `Tool` is the result turn, written as user content; `System` and
        // `Developer` here are only the leading ones, or `check_instruction_order`
        // refused them.
        Role::Tool | Role::User | Role::System | Role::Developer => {
            for part in &message.parts {
                push_user_part(model, calls, part, quirks, &mut blocks)?;
            }
        }
        // A role a future core adds: the user turn is the wire's only place
        // for content that is not the model's own, so it is not guessed at.
        other => {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("a message with role {other:?} on the converse wire"),
            });
        }
    }
    if blocks.is_empty() {
        // A turn with nothing the wire can carry is not dropped silently
        // unless it was genuinely empty: a part that produced no block is
        // either a policy (continuity decided not to replay) or a bug, and
        // only the first may pass.
        if !message.parts.is_empty() && !only_replayed(message) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!(
                    "the content of a {} message on the converse wire",
                    role_name(message.role)
                ),
            });
        }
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

/// Whether every part of a message is one a continuity policy may decide not
/// to replay: reasoning without a token, or an extension of another vendor.
fn only_replayed(message: &Message) -> bool {
    message.parts.iter().all(|part| match part {
        // Reasoning may be left out by the wire's replay rule, and a provider
        // tool's material is only resent with its token.
        Part::Reasoning(_) | Part::ProviderToolCall(_) | Part::ProviderToolResult(_) => true,
        // Another vendor's extension is not this wire's to send.
        Part::Extension(extension) => extension.namespace != BEDROCK_NAMESPACE,
        _ => false,
    })
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::Developer => "developer",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
        _ => "unknown",
    }
}

/// The namespace of this wire's extension parts: the exact name, not a prefix,
/// so another vendor whose name merely starts the same is not read as ours.
pub(crate) const BEDROCK_NAMESPACE: &str = "bedrock";

/// A part of an assistant turn: text, calls, media, and the reasoning the wire
/// makes it replay.
fn push_assistant_part(
    model: &ModelRef,
    continuity: &BedrockContinuity,
    calls: &CallIndex,
    history: &[Message],
    part: &Part,
    blocks: &mut Vec<ContentBlock>,
) -> Result<()> {
    match part {
        Part::Reasoning(reasoning) => {
            if let Some(block) = replay(model, continuity, history, reasoning)? {
                blocks.push(block);
            }
        }
        Part::Text(text) => blocks.push(ContentBlock::text(&text.text)),
        Part::Refusal(refusal) => blocks.push(ContentBlock::text(&refusal.text)),
        Part::Media(media) => blocks.push(media_block(model, media)?),
        Part::ToolCall(call) => blocks.push(super::super::tools::tool_use(calls, call)),
        Part::Extension(extension) if extension.namespace == BEDROCK_NAMESPACE => {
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
            blocks.push(super::super::tools::tool_result(
                model,
                calls,
                result,
                accepts_status(quirks),
            )?);
        }
        Part::Extension(extension) if extension.namespace == BEDROCK_NAMESPACE => {
            blocks.push(ContentBlock::Vendor(extension.data.clone()));
        }
        _ => {}
    }
    Ok(())
}

/// Whether the profile declares that this wire's models accept a tool result
/// status, which is a quirk of the wire and not a universal field.
fn accepts_status(quirks: &Quirks) -> bool {
    quirks
        .iter()
        .any(|quirk| matches!(quirk, Quirk::Host { name, .. } if name == "tool_result_status"))
}
