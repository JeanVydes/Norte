//! The `POST /v1/messages` request body: how a neutral request becomes this
//! wire's JSON.
//!
//! The body itself is assembled here; the cache breakpoints, the call index and
//! the tool choice live in their own submodules, and the per-part and per-tool
//! mappings in [`content`], [`reasoning`] and [`tools`].

use norte_core::{
    CallId, Error, GenerationCapabilities, MediaKind, MediaPart, MediaSource, Message, ModelRef,
    ModelRequest, Part, ReasoningEffort, ReasoningRequest, Result, Role, ToolKind, ToolResultPart,
    ToolSpec, splice_vendor_extensions,
};
use norte_http::{Quirk, Quirks};
use serde_json::Value;

use crate::WIRE_MESSAGES;
use crate::continuity::AnthropicContinuity;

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

use super::block::{TextKind, ToolUseBlock, ToolUseKind};
pub(super) use cache::CacheControl;
pub use cache::CacheTtl;
use cache::{
    boundary_at, cache_control, cache_ttl, cap_boundaries, has_cache_control, is_ttl_extension,
};
use calls::{CallIndex, call_index, vendor_call};
use choice::{ToolChoiceBody, tool_choice};
use content::{build_messages, system_blocks, text_block};
use output::{OutputConfig, output_config};
use reasoning::{effort_name, thinking_config};
use tools::{build_tools, media_block, tool_result_block};

use types::{
    Block, DocumentBlock, DocumentKind, FunctionTool, ImageBlock, ImageKind, MediaSourceBlock,
    MessagesBody, TextBlock, Thinking, ThinkingDisplay, Tool, ToolResultBlock, ToolResultContent,
    ToolResultKind, WireMessage, WireRole,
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
    capabilities: &GenerationCapabilities,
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
    capabilities: &GenerationCapabilities,
    request: &ModelRequest,
) -> Result<Value> {
    build_body(model, continuity, capabilities, request, false)
}

/// The Messages API defines distinct fields for streaming, counting and batch generation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Stream,
    Count,
    Batch,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub(crate) enum Prepared {
    Native(Box<MessagesBody>),
    // Only host-supplied dotted vendor extensions require a merged object.
    Extended(serde_json::Map<String, Value>),
}

pub(crate) fn prepare(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    capabilities: &GenerationCapabilities,
    request: &ModelRequest,
    quirks: &Quirks,
    mode: Mode,
) -> Result<Prepared> {
    let omit_breakpoints = quirks.contains(&Quirk::NoPromptCacheBreakpoints);
    let capped = if omit_breakpoints {
        Vec::new()
    } else {
        cap_boundaries(&request.cache_boundaries)
    };
    let body = build_typed(
        model,
        continuity,
        capabilities,
        request,
        mode,
        capped.as_slice(),
        quirks,
    )?;
    let extension_keys = request
        .extensions
        .keys()
        .filter(|key| key.family().as_str() == WIRE_MESSAGES && !is_ttl_extension(key));
    if mode != Mode::Stream
        && extension_keys
            .clone()
            .any(|key| key.path().split('.').next() == Some("stream"))
    {
        return Err(Error::Capability {
            model: model.clone(),
            feature: "stream is not a parameter on this Messages endpoint".into(),
        });
    }
    let body = if extension_keys.count() == 0 {
        Prepared::Native(Box::new(body))
    } else {
        let Value::Object(mut object) = serde_json::to_value(body)? else {
            return Err(Error::Codec("expected Messages object".into()));
        };
        let forward: std::collections::BTreeMap<_, _> = request
            .extensions
            .iter()
            .filter(|(key, _)| !is_ttl_extension(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        splice_vendor_extensions(model, WIRE_MESSAGES, &forward, &mut object)?;
        Prepared::Extended(object)
    };
    if omit_breakpoints && has_cache_control(&serde_json::to_value(&body)?) {
        return Err(Error::Capability {
            model: model.clone(),
            feature: "cache_control (profile declares NoPromptCacheBreakpoints)".into(),
        });
    }
    Ok(body)
}

#[cfg(test)]
fn build_body(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    capabilities: &GenerationCapabilities,
    request: &ModelRequest,
    stream: bool,
) -> Result<Value> {
    Ok(serde_json::to_value(prepare(
        model,
        continuity,
        capabilities,
        request,
        &Quirks::new(),
        if stream { Mode::Stream } else { Mode::Count },
    )?)?)
}

fn build_typed(
    model: &ModelRef,
    continuity: &AnthropicContinuity,
    capabilities: &GenerationCapabilities,
    request: &ModelRequest,
    mode: Mode,
    boundaries: &[u32],
    quirks: &Quirks,
) -> Result<MessagesBody> {
    let generation = mode != Mode::Count;
    if generation {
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

    let replay_reasoning = capabilities.reasoning().supported()
        && request.reasoning != norte_core::ReasoningRequest::Disabled;
    let body = MessagesBody {
        model: model.model.as_str().to_owned(),
        max_tokens: generation.then_some(max_tokens),
        stream: (mode == Mode::Stream).then_some(true),
        system: system_blocks(leading, boundaries, ttl),
        messages: build_messages(
            model,
            continuity,
            &calls,
            rest,
            replay_reasoning,
            instructions,
            boundaries,
            ttl,
            quirks,
        )?,
        tools: build_tools(model, &request.tools)?,
        tool_choice: tool_choice(model, &request.tools, &request.params)?,
        temperature: request.params.temperature.filter(|_| generation),
        top_p: request.params.top_p.filter(|_| generation),
        top_k: request.params.top_k.filter(|_| generation),
        stop_sequences: if generation {
            request.params.stop_sequences.clone()
        } else {
            Vec::new()
        },
        thinking: thinking_config(model, capabilities, request, max_tokens, quirks)?,
        output_config: output_config(request, quirks),
    };
    Ok(body)
}

fn instruction_count(messages: &[Message]) -> usize {
    messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count()
}
