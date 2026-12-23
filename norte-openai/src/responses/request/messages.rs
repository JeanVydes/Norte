//! The neutral conversation as the `Responses` wire's `input` items.
//!
//! Unlike the chat wire, this one takes a flat list: a message is one item, a
//! tool call another, a tool result another, and vendor material replays as the
//! item it was. Cache breakpoints are placed after the fact, on the last content
//! block of the message a boundary ends.

use norte_core::{
    ExtensionPart, Message, Part, ProviderToolCallPart, ProviderToolResultPart, ReasoningPart,
    Result, Role, ToolCallPart, ToolResultPart,
};
use serde_json::Value;

use super::super::types::{
    CacheBreakpoint, CacheMode, ContentBlock, FunctionCallItem, FunctionCallKind,
    FunctionCallOutputItem, FunctionCallOutputKind, InputItem, MessageBlock, MessageItem,
    MessageKind, RoleName,
};
use super::CallIndex;
use super::calls::vendor_call;
use super::media::media_block;

/// The input items of `messages`, with a cache breakpoint after each boundary.
///
/// `offset` is the count of leading instruction messages extracted into the
/// top-level `instructions` field; `boundaries` are 1-based exclusive end
/// indices into the full native conversation. Boundaries targeting extracted
/// instructions (`<= offset`) or messages that emit no cacheable message
/// content (such as bare `function_call` / `function_call_output` items) are
/// omitted rather than misattributed to an unrelated turn.
///
/// # Errors
///
/// Returns an error when a part cannot be expressed on this wire.
pub(super) fn build(
    continuity: &crate::continuity::OpenAiContinuity,
    calls: &CallIndex,
    messages: &[Message],
    offset: usize,
    boundaries: &[u32],
) -> Result<Vec<InputItem>> {
    let mut items = Vec::new();
    for (position, message) in messages.iter().enumerate() {
        let start = items.len();
        push_message(continuity, calls, message, &mut items)?;
        let end =
            u32::try_from(offset.saturating_add(position).saturating_add(1)).unwrap_or(u32::MAX);
        if boundaries.contains(&end) {
            if let Some((item, block)) = last_content_in_slice(&items, start) {
                set_breakpoint(&mut items, item, block);
            }
        }
    }
    Ok(items)
}

fn push_message(
    continuity: &crate::continuity::OpenAiContinuity,
    calls: &CallIndex,
    message: &Message,
    items: &mut Vec<InputItem>,
) -> Result<()> {
    match message.role {
        Role::Assistant => push_assistant(continuity, calls, message, items)?,
        other => push_content_message(message, other.into(), items)?,
    }
    push_tool_results(calls, message, items)
}

fn push_content_message(
    message: &Message,
    role: RoleName,
    items: &mut Vec<InputItem>,
) -> Result<()> {
    let content = content_blocks(&message.parts)?;
    if !content.is_empty() {
        items.push(InputItem::Message(MessageItem {
            kind: MessageKind::Message,
            role,
            content: wrap(content),
        }));
    }
    for part in &message.parts {
        if let Part::Extension(ExtensionPart { namespace, data }) = part {
            if namespace.starts_with("openai") {
                items.push(InputItem::Vendor(super::super::types::vendor_record(
                    data.clone(),
                )?));
            }
        }
    }
    Ok(())
}

fn push_assistant(
    continuity: &crate::continuity::OpenAiContinuity,
    calls: &CallIndex,
    message: &Message,
    items: &mut Vec<InputItem>,
) -> Result<()> {
    let content = assistant_content_blocks(&message.parts);
    if !content.is_empty() {
        items.push(InputItem::Message(MessageItem {
            kind: MessageKind::Message,
            role: RoleName::Assistant,
            content: wrap(content),
        }));
    }
    for part in &message.parts {
        match part {
            Part::Reasoning(ReasoningPart {
                continuity: Some(token),
                ..
            })
            | Part::ProviderToolCall(ProviderToolCallPart {
                continuity: Some(token),
                ..
            })
            | Part::ProviderToolResult(ProviderToolResultPart {
                continuity: Some(token),
                ..
            }) => items.push(InputItem::Vendor(super::super::types::vendor_record(
                continuity.decode(token)?,
            )?)),
            Part::ToolCall(call) => {
                items.push(InputItem::FunctionCall(tool_call_item(calls, call)));
            }
            Part::Extension(ExtensionPart { namespace, data })
                if namespace.starts_with("openai") =>
            {
                items.push(InputItem::Vendor(super::super::types::vendor_record(
                    data.clone(),
                )?));
            }
            _ => {}
        }
    }
    Ok(())
}

fn push_tool_results(
    calls: &CallIndex,
    message: &Message,
    items: &mut Vec<InputItem>,
) -> Result<()> {
    for part in &message.parts {
        if let Part::ToolResult(result) = part {
            items.push(InputItem::FunctionCallOutput(tool_result_item(
                calls, result,
            )?));
        }
    }
    Ok(())
}

fn tool_call_item(calls: &CallIndex, call: &ToolCallPart) -> FunctionCallItem {
    FunctionCallItem {
        kind: FunctionCallKind::FunctionCall,
        call_id: vendor_call(calls, call.call_id),
        name: call.name.to_string(),
        arguments: call.arguments.to_string(),
        id: calls.get(&call.call_id).and_then(|meta| meta.item.clone()),
    }
}

fn tool_result_item(calls: &CallIndex, result: &ToolResultPart) -> Result<FunctionCallOutputItem> {
    Ok(FunctionCallOutputItem {
        kind: FunctionCallOutputKind::FunctionCallOutput,
        call_id: vendor_call(calls, result.call_id),
        output: tool_output(result)?,
    })
}

fn tool_output(result: &ToolResultPart) -> Result<Value> {
    if result.parts.iter().any(|part| part.as_media().is_some()) {
        return Ok(serde_json::to_value(tool_output_blocks(result)?)?);
    }
    let carries_text = result.parts.iter().any(|part| part.as_text().is_some());
    // Text is authoritative (FR-TOOL-BASH-3): the host renders the text the
    // model reads, so structured data only answers for a result that carries no
    // text at all.
    if !carries_text {
        if let Some(structured) = &result.structured {
            return Ok(Value::String(structured.to_string()));
        }
    }
    let text: String = result
        .parts
        .iter()
        .filter_map(|part| part.as_text())
        .collect();
    Ok(Value::String(text))
}

fn content_blocks(parts: &[Part]) -> Result<Vec<ContentBlock>> {
    let mut blocks = Vec::new();
    for part in parts {
        match part {
            Part::Text(text) => blocks.push(ContentBlock::Input(
                super::super::types::InputBlock::InputText {
                    text: text.text.clone(),
                },
            )),
            Part::Refusal(refusal) => {
                blocks.push(ContentBlock::Input(
                    super::super::types::InputBlock::InputText {
                        text: refusal.text.clone(),
                    },
                ));
            }
            Part::Media(media) => blocks.push(media_block(media)?),
            _ => {}
        }
    }
    Ok(blocks)
}

fn assistant_content_blocks(parts: &[Part]) -> Vec<ContentBlock> {
    parts
        .iter()
        .filter_map(|part| match part {
            Part::Text(text) => Some(ContentBlock::Output(
                super::super::types::OutputBlock::OutputText {
                    text: text.text.clone(),
                },
            )),
            Part::Refusal(refusal) => Some(ContentBlock::Output(
                super::super::types::OutputBlock::Refusal {
                    refusal: refusal.text.clone(),
                },
            )),
            _ => None,
        })
        .collect()
}

/// The content blocks of a tool result, with structured data answering for a
/// result that carries no text at all (FR-TOOL-BASH-3).
fn tool_output_blocks(result: &ToolResultPart) -> Result<Vec<ContentBlock>> {
    let mut blocks = content_blocks(&result.parts)?;
    let carries_text = result.parts.iter().any(|part| part.as_text().is_some());
    if !carries_text {
        if let Some(structured) = &result.structured {
            blocks.insert(
                0,
                ContentBlock::Input(super::super::types::InputBlock::InputText {
                    text: structured.to_string(),
                }),
            );
        }
    }
    Ok(blocks)
}

fn last_content_in_slice(items: &[InputItem], start: usize) -> Option<(usize, usize)> {
    let tail = items.get(start..)?;
    let mut last = None;
    for (offset, item) in tail.iter().enumerate() {
        let InputItem::Message(message) = item else {
            continue;
        };
        if !message.content.is_empty() {
            let block = message.content.len().saturating_sub(1);
            last = Some((start.saturating_add(offset), block));
        }
    }
    last
}

/// Wraps content blocks as message entries, with no cache breakpoint yet: a
/// boundary places one later, on the last block of the message it ends.
fn wrap(content: Vec<ContentBlock>) -> Vec<MessageBlock> {
    content
        .into_iter()
        .map(|block| MessageBlock {
            block,
            prompt_cache_breakpoint: None,
        })
        .collect()
}

fn set_breakpoint(items: &mut [InputItem], item: usize, block: usize) {
    // Only a message can carry a breakpoint; a vendor item is not one, and
    // saying so in the match is the type doing its job.
    let Some(InputItem::Message(message)) = items.get_mut(item) else {
        return;
    };
    if let Some(target) = message.content.get_mut(block) {
        target.prompt_cache_breakpoint = Some(CacheBreakpoint {
            mode: CacheMode::Explicit,
        });
    }
}
