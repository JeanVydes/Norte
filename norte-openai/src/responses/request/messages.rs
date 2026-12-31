//! The neutral conversation as the `Responses` wire's `input` items.
//!
//! Unlike the chat wire, this one takes a flat list: a message is one item, a
//! tool call another, a tool result another, and vendor material replays as the
//! item it was. Cache breakpoints are placed after the fact, on the last content
//! block of the message a boundary ends.

use norte_core::{
    ContinuityAdapter, ContinuityToken, Error, ExtensionPart, Message, ModelRef, Part,
    ProviderToolCallPart, ProviderToolResultPart, ReasoningPart, ReasoningRequest, ReplayDecision,
    Result, Role, ToolCallPart, ToolResultPart,
};

use super::super::types::{
    ContentBlock, FunctionCallItem, FunctionCallKind, FunctionCallOutputItem,
    FunctionCallOutputKind, InputItem, MessageItem, MessageKind, RoleName,
};
use super::CallIndex;
use super::calls::vendor_call;
use super::messages_helpers::{
    content_blocks, last_content_in_slice, set_breakpoint, tool_output, wrap,
};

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
#[allow(
    clippy::too_many_arguments,
    reason = "internal wire encoder passes model, history, and reasoning request"
)]
pub(super) fn build(
    model: &ModelRef,
    continuity: &crate::continuity::OpenAiContinuity,
    calls: &CallIndex,
    messages: &[Message],
    reasoning_request: ReasoningRequest,
    offset: usize,
    boundaries: &[u32],
) -> Result<Vec<InputItem>> {
    let mut items = Vec::new();
    for (position, message) in messages.iter().enumerate() {
        let start = items.len();
        push_message(
            model,
            continuity,
            calls,
            messages,
            reasoning_request,
            message,
            &mut items,
        )?;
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
    model: &ModelRef,
    continuity: &crate::continuity::OpenAiContinuity,
    calls: &CallIndex,
    history: &[Message],
    reasoning_request: ReasoningRequest,
    message: &Message,
    items: &mut Vec<InputItem>,
) -> Result<()> {
    match message.role {
        Role::Assistant => push_assistant(
            model,
            continuity,
            calls,
            history,
            reasoning_request,
            message,
            items,
        )?,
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

fn replay_vendor_item(
    model: &ModelRef,
    continuity: &crate::continuity::OpenAiContinuity,
    history: &[Message],
    token: &ContinuityToken,
) -> Result<Option<InputItem>> {
    match continuity.replay(model, history, token) {
        ReplayDecision::Replay => Ok(Some(InputItem::Vendor(super::super::types::vendor_record(
            continuity.decode(token)?,
        )?))),
        ReplayDecision::Drop => Ok(None),
        ReplayDecision::Block(reason) => Err(Error::ContinuityBlocked(reason)),
        _ => Err(Error::ContinuityBlocked(
            "openai responses continuity: unsupported replay decision".to_owned(),
        )),
    }
}

fn flush_assistant_content(pending: &mut Vec<ContentBlock>, items: &mut Vec<InputItem>) {
    if !pending.is_empty() {
        items.push(InputItem::Message(MessageItem {
            kind: MessageKind::Message,
            role: RoleName::Assistant,
            content: wrap(std::mem::take(pending)),
        }));
    }
}

fn push_assistant(
    model: &ModelRef,
    continuity: &crate::continuity::OpenAiContinuity,
    calls: &CallIndex,
    history: &[Message],
    reasoning_request: ReasoningRequest,
    message: &Message,
    items: &mut Vec<InputItem>,
) -> Result<()> {
    let mut pending_content = Vec::new();
    for part in &message.parts {
        match part {
            Part::Text(text) => pending_content.push(ContentBlock::Output(
                super::super::types::OutputBlock::OutputText {
                    text: text.text.clone(),
                },
            )),
            Part::Refusal(refusal) => pending_content.push(ContentBlock::Output(
                super::super::types::OutputBlock::Refusal {
                    refusal: refusal.text.clone(),
                },
            )),
            Part::Reasoning(ReasoningPart {
                continuity: Some(token),
                ..
            }) => {
                if reasoning_request != ReasoningRequest::Disabled {
                    if let Some(item) = replay_vendor_item(model, continuity, history, token)? {
                        flush_assistant_content(&mut pending_content, items);
                        items.push(item);
                    }
                }
            }
            Part::ProviderToolCall(ProviderToolCallPart {
                continuity: Some(token),
                ..
            })
            | Part::ProviderToolResult(ProviderToolResultPart {
                continuity: Some(token),
                ..
            }) => {
                if let Some(item) = replay_vendor_item(model, continuity, history, token)? {
                    flush_assistant_content(&mut pending_content, items);
                    items.push(item);
                }
            }
            Part::ToolCall(call) => {
                flush_assistant_content(&mut pending_content, items);
                items.push(InputItem::FunctionCall(tool_call_item(calls, call)));
            }
            Part::Extension(ExtensionPart { namespace, data })
                if namespace.starts_with("openai") =>
            {
                flush_assistant_content(&mut pending_content, items);
                items.push(InputItem::Vendor(super::super::types::vendor_record(
                    data.clone(),
                )?));
            }
            _ => {}
        }
    }
    flush_assistant_content(&mut pending_content, items);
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
