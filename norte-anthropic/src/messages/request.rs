use std::collections::BTreeMap;

use norte_core::{
    CallId, Capabilities, Error, MediaKind, MediaPart, MediaSource, Message, ModelRef,
    ModelRequest, Part, ReasoningEffort, ReasoningRequest, Result, Role, ToolChoice, ToolKind,
    ToolResultPart, ToolSpec, splice_vendor_extensions,
};
use norte_http::{Quirk, Quirks};
use serde_json::Value;

use crate::WIRE_MESSAGES;
use crate::continuity::AnthropicContinuity;
use crate::json::{base64_encode, opt_str};

mod content;
mod reasoning;
mod tools;
mod types;

use content::{build_messages, system_blocks, text_block};
use reasoning::{effort_name, thinking_config};
use tools::{build_tools, media_block, tool_result_block};

use types::{
    Block, CacheControl, CacheControlKind, DocumentBlock, DocumentKind, FunctionTool, ImageBlock,
    ImageKind, MediaSourceBlock, MessagesBody, OutputConfig, OutputFormat, OutputFormatKind,
    TextBlock, TextKind, Thinking, ThinkingDisplay, Tool, ToolChoiceBody, ToolResultBlock,
    ToolResultContent, ToolResultKind, ToolUseBlock, ToolUseKind, WireMessage, WireRole,
};

/// Fallback `max_tokens` for the Messages wire, which requires the field. Hosts
/// should set `GenerationParams::max_output_tokens` on the request.
const DEFAULT_MAX_TOKENS: u64 = 4096;

/// The smallest thinking budget the Messages API accepts.
const MIN_THINKING_BUDGET: u32 = 1024;

type CallIndex = BTreeMap<CallId, String>;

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

fn has_cache_control(body: &Value) -> bool {
    fn has_marker(block: &Value) -> bool {
        block.get("cache_control").is_some()
    }

    fn blocks_have_marker(blocks: &Value) -> bool {
        blocks
            .as_array()
            .is_some_and(|items| items.iter().any(has_marker))
    }

    has_marker(body)
        || body.get("system").is_some_and(blocks_have_marker)
        || body.get("tools").is_some_and(blocks_have_marker)
        || body
            .get("messages")
            .and_then(Value::as_array)
            .is_some_and(|messages| {
                messages.iter().any(|message| {
                    has_marker(message) || message.get("content").is_some_and(blocks_have_marker)
                })
            })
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
    let system = system_blocks(leading, boundaries, ttl);
    let messages = build_messages(
        continuity,
        &calls,
        rest,
        instructions,
        boundaries,
        ttl,
        quirks,
    )?;
    let tools = build_tools(model, &request.tools)?;
    let tool_choice = tool_choice(model, &request.tools, &request.params)?;
    let (thinking, output_config) = if stream {
        (
            thinking_config(model, capabilities, request, max_tokens, quirks)?,
            output_config(request, quirks),
        )
    } else {
        (None, None)
    };

    let body = MessagesBody {
        model: model.model.as_str().to_owned(),
        max_tokens: stream.then_some(max_tokens),
        stream: stream.then_some(true),
        system,
        messages,
        tools,
        tool_choice,
        temperature: request.params.temperature.filter(|_| stream),
        top_p: request.params.top_p.filter(|_| stream),
        top_k: request.params.top_k.filter(|_| stream),
        stop_sequences: if stream {
            request.params.stop_sequences.clone()
        } else {
            Vec::new()
        },
        thinking,
        output_config,
    };
    let mut body = serde_json::to_value(&body)?;
    let body = body
        .as_object_mut()
        .ok_or_else(|| Error::Codec("anthropic: the body is not an object".to_owned()))?;
    splice_vendor_extensions(model, WIRE_MESSAGES, &request.extensions, body)?;
    Ok(Value::Object(body.clone()))
}

/// The generation settings that are not sampling, when the request has any.
///
/// The effort is the neutral name, or the one the wire's rename map gives it
/// ([`Quirk::ReasoningEffortMap`]).
fn output_config(request: &ModelRequest, quirks: &Quirks) -> Option<OutputConfig> {
    let effort = effort_name(request.reasoning);
    let format = request
        .params
        .output_schema
        .as_ref()
        .map(|schema| OutputFormat {
            kind: OutputFormatKind::JsonSchema,
            schema: schema.clone(),
        });
    let spelled = effort.map(|name| rename(quirks, name));
    (spelled.is_some() || format.is_some()).then_some(OutputConfig {
        effort: spelled,
        format,
    })
}

/// The effort name as the wire spells it: the rename map's value, or the
/// neutral name when the map has no entry for it.
///
/// The answer is owned because it may come from either the map (borrowed from
/// `quirks`) or the neutral name (a constant): a single borrowed lifetime could
/// not cover both.
fn rename(quirks: &Quirks, name: &str) -> String {
    quirks
        .iter()
        .find_map(|quirk| match quirk {
            Quirk::ReasoningEffortMap(map) => Some(map),
            _ => None,
        })
        .and_then(|map| map.get(name))
        .cloned()
        .unwrap_or_else(|| name.to_owned())
}

fn instruction_count(messages: &[Message]) -> usize {
    messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count()
}

/// The vendor extension that asks for a cache TTL other than the default.
///
/// `cache_control` is `{ "type": "ephemeral", "ttl": "5m" | "1h" }`: the
/// breakpoint is the same, the entry it leaves behind lives 5 minutes by
/// default or an hour when asked. It is an extension and not a neutral field
/// because the TTL is Anthropic's own pricing knob, and the other wires have no
/// equivalent.
const CACHE_CONTROL_TTL: &str = "cache_control_ttl";

/// How long a `cache_control` breakpoint's entry lives.
///
/// The Messages API has exactly two: five minutes, the default every breakpoint
/// gets, and one hour, which is priced differently and has to be asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CacheTtl {
    /// The default lifetime, five minutes.
    #[default]
    FiveMinutes,
    /// One hour, for a prefix reused less often.
    OneHour,
}

impl CacheTtl {
    /// The wire spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5m",
            Self::OneHour => "1h",
        }
    }

    /// The TTL a wire value names, or `None` for anything that is not one of
    /// the two the API has.
    #[must_use]
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "5m" => Some(Self::FiveMinutes),
            "1h" => Some(Self::OneHour),
            _ => None,
        }
    }
}

/// The `cache_control` object every breakpoint carries.
fn cache_control(ttl: CacheTtl) -> CacheControl {
    CacheControl {
        kind: CacheControlKind::Ephemeral,
        // The default is what an omitted `ttl` means, so it is not written.
        ttl: match ttl {
            CacheTtl::FiveMinutes => None,
            ttl @ CacheTtl::OneHour => Some(ttl.as_str()),
        },
    }
}

/// The requested TTL, read from the request's vendor extensions.
///
/// A value that is not one of the two TTLs is the default, not an error the
/// host only discovers from the provider.
fn cache_ttl(request: &ModelRequest) -> CacheTtl {
    request
        .extensions
        .iter()
        .find_map(|(key, value)| {
            (key.path() == Some(CACHE_CONTROL_TTL)
                && key.family().map(norte_core::WireFamily::as_str) == Some(WIRE_MESSAGES))
            .then(|| value.as_str().and_then(CacheTtl::from_str))
            .flatten()
        })
        .unwrap_or_default()
}

fn boundary_at(boundaries: &[u32], position: usize) -> bool {
    let end = u32::try_from(position.saturating_add(1)).unwrap_or(u32::MAX);
    boundaries.contains(&end)
}

/// The `tool_choice` of a request, in the Messages spelling: a tagged object,
/// not a string, and the only wire of the four with `disable_parallel_tool_use`.
///
/// # Errors
///
/// Returns [`Error::Capability`] when the chosen tool is not among the declared
/// ones: the vendor would reject the body, and a request known to be rejected is
/// refused here instead.
fn tool_choice(
    model: &ModelRef,
    tools: &[ToolSpec],
    params: &norte_core::GenerationParams,
) -> Result<Option<ToolChoiceBody>> {
    let Some(choice) = &params.tool_choice else {
        return Ok(None);
    };
    if let ToolChoice::Tool(name) = choice {
        if !tools.iter().any(|tool| tool.name == *name) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("tool choice `{name}` is not a declared tool"),
            });
        }
    }
    let name = match choice {
        ToolChoice::Tool(name) => Some(name.to_string()),
        _ => None,
    };
    Ok(ToolChoiceBody::new(
        choice,
        name,
        params.disable_parallel_tool_use == Some(true),
    ))
}

fn call_index(continuity: &AnthropicContinuity, messages: &[Message]) -> CallIndex {
    let mut index = CallIndex::new();
    for message in messages {
        for part in &message.parts {
            let Part::ToolCall(call) = part else {
                continue;
            };
            let Some(token) = &call.continuity else {
                continue;
            };
            let Ok(value) = continuity.decode(token) else {
                continue;
            };
            let Some(vendor) = opt_str(&value, "tool_use_id") else {
                continue;
            };
            index.insert(call.call_id, vendor.to_owned());
        }
    }
    index
}

fn vendor_call(calls: &CallIndex, id: CallId) -> String {
    calls.get(&id).map_or_else(|| id.to_string(), Clone::clone)
}

#[cfg(test)]
mod tests;
