use norte_core::{
    Error, Message, ModelRef, ModelRequest, ReasoningRequest, Result, SESSION_EXTENSION,
    ToolChoice, ToolKind, ToolSpec, splice_vendor_extensions,
};
use norte_http::{Quirk, Quirks};
use serde_json::{Value, json};

use crate::WIRE_RESPONSES;
use crate::continuity::OpenAiContinuity;

use super::types::{
    Effort, ForcedFunction, FormatKind, Include, Reasoning, ResponsesBody, Summary, TextConfig,
    TextFormat, ToolChoice as WireToolChoice,
};

mod calls;
mod media;
mod messages;

pub(super) use calls::{CallIndex, call_index};
use messages::build as build_input;

pub(crate) fn build_with_quirks(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    request: &ModelRequest,
) -> Result<Value> {
    request.params.validate()?;
    let (instructions, conversation) = split_instructions(&request.messages);
    let calls = call_index(continuity, &request.messages);
    let boundaries: &[u32] = if quirks.contains(&Quirk::NoPromptCacheBreakpoints) {
        &[]
    } else {
        request.cache_boundaries.as_slice()
    };
    let input = build_input(continuity, &calls, conversation, boundaries)?;

    let mut include: Vec<Include> = Vec::new();
    let reasoning = build_reasoning(request.reasoning);
    if reasoning.is_some() {
        include.push(Include::ReasoningEncryptedContent);
    }
    if request.params.logprobs.is_some() {
        include.push(Include::MessageOutputTextLogprobs);
    }
    let body = ResponsesBody {
        model: model.model.as_str().to_owned(),
        input,
        stream: true,
        store: false,
        instructions,
        tools: if request.tools.is_empty() {
            Vec::new()
        } else {
            build_tools(model, &request.tools)?
        },
        tool_choice: tool_choice(model, &request.tools, &request.params)?,
        parallel_tool_calls: (request.params.disable_parallel_tool_use == Some(true))
            .then_some(false),
        reasoning,
        include,
        text: build_text(request),
        max_output_tokens: request.params.max_output_tokens,
        temperature: request.params.temperature,
        top_p: request.params.top_p,
        top_logprobs: request.params.logprobs,
        prompt_cache_key: if quirks.contains(&Quirk::NoPromptCacheKey) {
            None
        } else {
            request
                .extensions
                .get(&SESSION_EXTENSION)
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        },
    };
    let mut body = serde_json::to_value(&body)?;
    let body = body
        .as_object_mut()
        .ok_or_else(|| Error::Codec("openai responses: the body is not an object".to_owned()))?;
    splice_vendor_extensions(model, WIRE_RESPONSES, &request.extensions, body)?;
    validate_quirks(model, quirks, body)?;
    Ok(Value::Object(body.clone()))
}

fn validate_quirks(
    model: &ModelRef,
    quirks: &Quirks,
    body: &serde_json::Map<String, Value>,
) -> Result<()> {
    // Only fields this wire supports are restricted; seed and stop are Chat-only.
    // Inspect nested fields after splicing both object and dotted extensions.
    for (quirk, field, requested) in [
        (
            Quirk::NoPromptCacheKey,
            "prompt_cache_key",
            body.contains_key("prompt_cache_key"),
        ),
        (
            Quirk::NoPromptCacheBreakpoints,
            "input[*].content[*].prompt_cache_breakpoint",
            body.get("input")
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item.get("content")
                            .and_then(Value::as_array)
                            .is_some_and(|blocks| {
                                blocks
                                    .iter()
                                    .any(|block| block.get("prompt_cache_breakpoint").is_some())
                            })
                    })
                }),
        ),
    ] {
        if quirks.contains(&quirk) && requested {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("`{field}` (the vendor declares {quirk:?})"),
            });
        }
    }
    Ok(())
}

fn split_instructions(messages: &[Message]) -> (Option<String>, &[Message]) {
    let count = messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count();
    if count == 0 {
        return (None, messages);
    }
    let (leading, rest) = messages.split_at(count.min(messages.len()));
    let joined: Vec<String> = leading
        .iter()
        .map(Message::text)
        .filter(|text| !text.is_empty())
        .collect();
    let instructions = if joined.is_empty() {
        None
    } else {
        Some(joined.join("\n\n"))
    };
    (instructions, rest)
}

fn build_reasoning(request: ReasoningRequest) -> Option<Reasoning> {
    // The neutral enum is the vocabulary; only the spelling is this wire's.
    // `Disabled` is the wire's own `none`, which the neutral enum has no
    // variant for because "off" is a request mode, not an effort.
    let effort = match request {
        ReasoningRequest::Disabled => Effort::None,
        ReasoningRequest::Effort(effort) => Effort::Level(effort),
        _ => return None,
    };
    Some(Reasoning {
        effort,
        summary: Summary::Auto,
    })
}

fn build_text(request: &ModelRequest) -> Option<TextConfig> {
    let schema = request.params.output_schema.clone()?;
    Some(TextConfig {
        format: TextFormat {
            kind: FormatKind::JsonSchema,
            name: "output".to_owned(),
            schema,
            strict: true,
        },
    })
}

/// # Errors
///
/// Returns [`Error::Capability`] for a provider tool whose declaration the host
/// omitted, so a non-function tool is never silently dropped (Section 12
/// preamble).
fn build_tools(model: &ModelRef, tools: &[ToolSpec]) -> Result<Vec<Value>> {
    let mut out = Vec::with_capacity(tools.len());
    for tool in tools {
        if matches!(tool.kind, ToolKind::Function) {
            out.push(json!({
                "type": "function",
                "name": tool.name.as_str(),
                "description": tool.description,
                "parameters": tool.parameters,
                "strict": false,
            }));
        } else {
            out.push(tool.provider_declaration(model, "responses")?.clone());
        }
    }
    Ok(out)
}

/// The `tool_choice` of a request, in the `Responses` spelling: a string for the
/// three modes and a tagged function object to force one tool.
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
) -> Result<Option<WireToolChoice>> {
    let Some(choice) = &params.tool_choice else {
        return Ok(None);
    };
    Ok(Some(match choice {
        ToolChoice::Auto => WireToolChoice::Mode(super::types::Mode::Auto),
        ToolChoice::None => WireToolChoice::Mode(super::types::Mode::None),
        ToolChoice::Required => WireToolChoice::Mode(super::types::Mode::Required),
        ToolChoice::Tool(name) => {
            if !tools.iter().any(|tool| tool.name == *name) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("tool choice `{name}` is not a declared tool"),
                });
            }
            WireToolChoice::Function(ForcedFunction {
                kind: super::types::FunctionKind::Function,
                name: name.as_str().to_owned(),
            })
        }
        // A variant a future core adds: the vendor's default is the only
        // honest answer, not a guess at what it meant.
        _ => return Ok(None),
    }))
}
