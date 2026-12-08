//! The `POST /v1/messages` request body: how a neutral request becomes this
//! wire's JSON.
//!
//! The body itself is assembled here; the cache breakpoints, the call index and
//! the tool choice live in their own submodules, and the per-part and per-tool
//! mappings in [`content`], [`reasoning`] and [`tools`].

use norte_core::{
    CallId, Capabilities, Error, MediaKind, MediaPart, MediaSource, Message, ModelRef,
    ModelRequest, Part, ReasoningEffort, ReasoningRequest, Result, Role, ToolKind, ToolResultPart,
    ToolSpec, splice_vendor_extensions,
};
use norte_http::{Quirk, Quirks};
use serde_json::Value;

use crate::WIRE_MESSAGES;
use crate::continuity::AnthropicContinuity;
use crate::json::base64_encode;

mod cache;
mod calls;
mod choice;
mod content;
mod output;
mod reasoning;
mod tools;
mod types;

#[cfg(test)]
#[path = "../../tests/unit/messages/request/mod.rs"]
mod tests;

pub use cache::CacheTtl;
use cache::{CacheControl, boundary_at, cache_control, cache_ttl, has_cache_control};
use calls::{CallIndex, call_index, vendor_call};
use choice::{ToolChoiceBody, tool_choice};
use content::{build_messages, system_blocks, text_block};
use output::{OutputConfig, output_config};
use reasoning::{effort_name, thinking_config};
use tools::{build_tools, media_block, tool_result_block};

use types::{
    Block, DocumentBlock, DocumentKind, FunctionTool, ImageBlock, ImageKind, MediaSourceBlock,
    MessagesBody, TextBlock, TextKind, Thinking, ThinkingDisplay, Tool, ToolResultBlock,
    ToolResultContent, ToolResultKind, ToolUseBlock, ToolUseKind, WireMessage, WireRole,
};

/// Fallback `max_tokens` for the Messages wire, which requires the field. Hosts
/// should set `GenerationParams::max_output_tokens` on the request.
const DEFAULT_MAX_TOKENS: u64 = 4096;

/// The smallest thinking budget the Messages API accepts.
const MIN_THINKING_BUDGET: u32 = 1024;

/// Builds the wire body for one Messages request.
///
/// # Errors
///
/// Returns an error when a part cannot be expressed on this wire, for example an
/// audio part or a blob that no [`MediaAdapter`] resolved.
///
/// [`MediaAdapter`]: norte_core::MediaAdapter
#[cfg(test)]
pub(crate) fn build(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    capabilities: &Capabilities,
    request: &ModelRequest,
) -> Result<Value> {
    build_body(model, continuity, capabilities, request, true)
}

/// Builds the wire body for a `count_tokens` call, which accepts the prompt but
/// no generation parameters.
///
/// # Errors
///
/// Returns an error when a part cannot be expressed on this wire.
#[cfg(test)]
pub(crate) fn build_count(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    capabilities: &Capabilities,
    request: &ModelRequest,
) -> Result<Value> {
    build_body(model, continuity, capabilities, request, false)
}

/// Builds and validates a request using the host's declared wire quirks.
pub(crate) fn build_with_quirks(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    capabilities: &Capabilities,
    request: &ModelRequest,
    quirks: &Quirks,
    stream: bool,
) -> Result<Value> {
    let omit_breakpoints = quirks.contains(&Quirk::NoPromptCacheBreakpoints);
    let boundaries = if omit_breakpoints {
        &[]
    } else {
        request.cache_boundaries.as_slice()
    };
    let body = build_body_with_boundaries(
        model,
        continuity,
        capabilities,
        request,
        stream,
        boundaries,
        quirks,
    )?;
    if omit_breakpoints && has_cache_control(&body) {
        return Err(Error::Capability {
            model: model.clone(),
            feature: "cache_control (profile declares NoPromptCacheBreakpoints)".to_owned(),
        });
    }
    Ok(body)
}

#[cfg(test)]
fn build_body(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    capabilities: &Capabilities,
    request: &ModelRequest,
    stream: bool,
) -> Result<Value> {
    build_body_with_boundaries(
        model,
        continuity,
        capabilities,
        request,
        stream,
        &request.cache_boundaries,
        &Quirks::new(),
    )
}

fn build_body_with_boundaries(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    capabilities: &Capabilities,
    request: &ModelRequest,
    stream: bool,
    boundaries: &[u32],
    quirks: &Quirks,
) -> Result<Value> {
    if stream {
        request.params.validate()?;
    }
    let instructions = instruction_count(&request.messages);
    let calls = call_index(continuity, &request.messages);
    let max_tokens = request
        .params
        .max_output_tokens
        .unwrap_or(DEFAULT_MAX_TOKENS);
    let ttl = cache_ttl(request);
    let (leading, rest) = request
        .messages
        .split_at(instructions.min(request.messages.len()));

    let body = MessagesBody {
        model: model.model.as_str().to_owned(),
        max_tokens: stream.then_some(max_tokens),
        stream: stream.then_some(true),
        system: system_blocks(leading, boundaries, ttl),
        messages: build_messages(
            continuity,
            &calls,
            rest,
            instructions,
            boundaries,
            ttl,
            quirks,
        )?,
        tools: build_tools(model, &request.tools)?,
        tool_choice: tool_choice(model, &request.tools, &request.params)?,
        temperature: request.params.temperature.filter(|_| stream),
        top_p: request.params.top_p.filter(|_| stream),
        top_k: request.params.top_k.filter(|_| stream),
        stop_sequences: if stream {
            request.params.stop_sequences.clone()
        } else {
            Vec::new()
        },
        thinking: if stream {
            thinking_config(model, capabilities, request, max_tokens, quirks)?
        } else {
            None
        },
        output_config: if stream {
            output_config(request, quirks)
        } else {
            None
        },
    };
    let mut body = serde_json::to_value(&body)?;
    let body = body
        .as_object_mut()
        .ok_or_else(|| Error::Codec("anthropic: the body is not an object".to_owned()))?;
    splice_vendor_extensions(model, WIRE_MESSAGES, &request.extensions, body)?;
    Ok(Value::Object(body.clone()))
}

fn instruction_count(messages: &[Message]) -> usize {
    messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count()
}
