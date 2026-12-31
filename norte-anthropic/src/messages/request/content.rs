//! How a message's parts become this wire's content blocks.

use norte_core::{ContinuityAdapter, ContinuityToken, Error, ModelRef, ReplayDecision};
use norte_http::Quirks;

use super::{
    AnthropicContinuity, Block, CacheTtl, CallIndex, Message, Part, Result, Role, TextBlock,
    TextKind, ToolUseBlock, ToolUseKind, Value, WireMessage, WireRole, boundary_at, cache_control,
    media_block, tool_result_block, vendor_call,
};

pub(super) fn system_blocks(messages: &[Message], boundaries: &[u32], ttl: CacheTtl) -> Vec<Block> {
    messages
        .iter()
        .enumerate()
        .filter_map(|(position, message)| {
            let text = message.text();
            if text.is_empty() {
                return None;
            }
            Some(Block::Text(TextBlock {
                kind: TextKind::Text,
                text,
                cache_control: boundary_at(boundaries, position).then(|| cache_control(ttl)),
            }))
        })
        .collect()
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal wire encoder passes model, history, and cache context"
)]
pub(super) fn build_messages(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    calls: &CallIndex,
    messages: &[Message],
    replay_reasoning: bool,
    offset: usize,
    boundaries: &[u32],
    ttl: CacheTtl,
    quirks: &Quirks,
) -> Result<Vec<WireMessage>> {
    let mut out = Vec::new();
    for (position, message) in messages.iter().enumerate() {
        let mark = boundary_at(boundaries, offset.saturating_add(position));
        push_message(
            model,
            continuity,
            calls,
            messages,
            replay_reasoning,
            message,
            mark,
            ttl,
            quirks,
            &mut out,
        )?;
    }
    Ok(out)
}

/// The Anthropic role policy (FR-ROLE-2).
///
/// Leading `System`/`Developer` messages become the top-level `system` field.
/// A `System`/`Developer` message that appears mid-conversation is rendered as a
/// `user` turn carrying the instruction text verbatim; consecutive same-role
/// turns stay distinct so cache boundaries remain addressable. This is how a
/// mid-run instruction update reaches the model.
#[allow(
    clippy::too_many_arguments,
    reason = "internal wire encoder passes model, history, and cache context"
)]
pub(super) fn push_message(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    calls: &CallIndex,
    history: &[Message],
    replay_reasoning: bool,
    message: &Message,
    mark: bool,
    ttl: CacheTtl,
    quirks: &Quirks,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    match message.role {
        Role::Assistant => push_assistant(
            model,
            continuity,
            calls,
            history,
            replay_reasoning,
            message,
            mark,
            ttl,
            quirks,
            out,
        ),
        _ => push_user(
            model, continuity, calls, history, message, mark, ttl, quirks, out,
        ),
    }
}

fn replay_vendor_block(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    history: &[Message],
    token: &ContinuityToken,
) -> Result<Option<Block>> {
    match continuity.replay(model, history, token) {
        ReplayDecision::Replay => Ok(Some(Block::Vendor(continuity.decode(token)?))),
        ReplayDecision::Drop => Ok(None),
        ReplayDecision::Block(reason) => Err(Error::ContinuityBlocked(reason)),
        _ => Err(Error::ContinuityBlocked(
            "anthropic continuity: unsupported replay decision".to_owned(),
        )),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal wire encoder passes model, history, and cache context"
)]
pub(super) fn push_user(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    calls: &CallIndex,
    history: &[Message],
    message: &Message,
    mark: bool,
    ttl: CacheTtl,
    quirks: &Quirks,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    let mut blocks = Vec::new();
    for part in &message.parts {
        match part {
            Part::Text(text) => blocks.push(Block::Text(text_block(&text.text))),
            Part::Refusal(refusal) => blocks.push(Block::Text(text_block(&refusal.text))),
            Part::Media(media) => blocks.push(media_block(media, quirks)?),
            Part::ToolResult(result) => {
                blocks.push(Block::ToolResult(tool_result_block(calls, result, quirks)?));
            }
            Part::ProviderToolResult(result) => {
                if let Some(token) = &result.continuity {
                    if let Some(block) = replay_vendor_block(model, continuity, history, token)? {
                        blocks.push(block);
                    }
                }
            }
            Part::Extension(extension) if extension.namespace.starts_with("anthropic") => {
                blocks.push(Block::Vendor(extension.data.clone()));
            }
            _ => {}
        }
    }
    push_blocks(WireRole::User, blocks, mark, ttl, out);
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal wire encoder passes model, history, and cache context"
)]
pub(super) fn push_assistant(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    calls: &CallIndex,
    history: &[Message],
    replay_reasoning: bool,
    message: &Message,
    mark: bool,
    ttl: CacheTtl,
    quirks: &Quirks,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    let mut blocks = Vec::new();
    for part in &message.parts {
        match part {
            Part::Reasoning(reasoning) => {
                if replay_reasoning {
                    if let Some(token) = &reasoning.continuity {
                        if let Some(block) = replay_vendor_block(model, continuity, history, token)?
                        {
                            blocks.push(block);
                        }
                    }
                }
            }
            Part::Text(text) => blocks.push(Block::Text(text_block(&text.text))),
            Part::Refusal(refusal) => blocks.push(Block::Text(text_block(&refusal.text))),
            Part::Media(media) => blocks.push(media_block(media, quirks)?),
            Part::ToolCall(call) => blocks.push(Block::ToolUse(ToolUseBlock {
                kind: ToolUseKind::ToolUse,
                id: vendor_call(calls, call.call_id),
                name: call.name.to_string(),
                input: call.arguments.clone(),
                cache_control: None,
            })),
            Part::ProviderToolCall(call) => {
                if let Some(token) = &call.continuity {
                    if let Some(block) = replay_vendor_block(model, continuity, history, token)? {
                        blocks.push(block);
                    }
                }
            }
            Part::ProviderToolResult(result) => {
                if let Some(token) = &result.continuity {
                    if let Some(block) = replay_vendor_block(model, continuity, history, token)? {
                        blocks.push(block);
                    }
                }
            }
            Part::Extension(extension) if extension.namespace.starts_with("anthropic") => {
                blocks.push(Block::Vendor(extension.data.clone()));
            }
            _ => {}
        }
    }
    push_blocks(WireRole::Assistant, blocks, mark, ttl, out);
    Ok(())
}

/// One text block, with no cache breakpoint: a breakpoint is placed on the
/// last block of a marked turn, not on each one.
pub(super) fn text_block(text: &str) -> TextBlock {
    TextBlock {
        kind: TextKind::Text,
        text: text.to_owned(),
        cache_control: None,
    }
}

pub(super) fn push_blocks(
    role: WireRole,
    mut blocks: Vec<Block>,
    mark: bool,
    ttl: CacheTtl,
    out: &mut Vec<WireMessage>,
) {
    if blocks.is_empty() {
        return;
    }
    if mark {
        mark_last_cacheable(&mut blocks, ttl);
    }
    out.push(WireMessage {
        role,
        content: blocks,
    });
}

/// Places the cache breakpoint on the last block Anthropic may cache.
///
/// Thinking blocks cannot carry `cache_control`; when a boundary lands on an
/// assistant turn that ends in one, walk back to the text, tool call or tool
/// result that precedes it. The thinking block is still inside the cached
/// prefix, which is what keeps the continuity and the cache aligned.
pub(super) fn mark_last_cacheable(blocks: &mut [Block], ttl: CacheTtl) {
    for block in blocks.iter_mut().rev() {
        let marker = cache_control(ttl);
        match block {
            Block::Text(text) => text.cache_control = Some(marker),
            Block::ToolUse(call) => call.cache_control = Some(marker),
            Block::ToolResult(result) => result.cache_control = Some(marker),
            Block::Image(image) => image.cache_control = Some(marker),
            Block::Document(document) => document.cache_control = Some(marker),
            Block::Vendor(value) => {
                let kind = value.get("type").and_then(Value::as_str);
                if matches!(kind, Some("thinking" | "redacted_thinking")) {
                    continue;
                }
                // A vendor block is replayed verbatim, so its breakpoint is
                // written into the object it already is.
                if let Value::Object(fields) = value {
                    fields.insert(
                        "cache_control".to_owned(),
                        serde_json::to_value(marker).unwrap_or_default(),
                    );
                }
            }
        }
        return;
    }
}
