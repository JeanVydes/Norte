use norte_core::{
    Error, Message, ModelRef, ModelRequest, ReasoningRequest, Result, ToolChoice, ToolKind,
    ToolSpec,
};
use norte_http::{Quirk, Quirks};

use crate::continuity::OpenAiContinuity;

use super::types::{
    Effort, ForcedFunction, FormatKind, GenerationOptions, Include, Reasoning, ResponsesBody,
    ResponsesPrompt, Summary, TextConfig, TextFormat, Tool, ToolChoice as WireToolChoice,
};

mod calls;
mod media;
mod messages;
mod messages_helpers;
mod prepare;

pub(super) use prepare::{Mode, Prepared};

use calls::CallIndex;
use messages::build as build_input;

pub(super) fn prepare<'a>(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    request: &ModelRequest,
    reasoning_request: ReasoningRequest,
    include_encrypted: bool,
    mode: Mode<'a>,
) -> Result<Prepared<'a>> {
    request.params.validate()?;
    let (instructions, conversation, instruction_count) = split_instructions(&request.messages);
    let options = mode.options();
    if let Some(reference) = options.continuation {
        reference.validate()?;
    }
    let calls = calls::index_messages(
        continuity,
        options.tool_call_history.iter().chain(&request.messages),
    );
    if options.continuation.is_some() {
        for result in conversation
            .iter()
            .flat_map(|message| &message.parts)
            .filter_map(norte_core::Part::as_tool_result)
        {
            if !calls.contains_key(&result.call_id) {
                return Err(Error::InvalidInput(
                    "a continued Responses tool result requires its original tool call".into(),
                ));
            }
        }
    }
    let boundaries: &[u32] = if quirks.contains(&Quirk::NoPromptCacheBreakpoints) {
        &[]
    } else {
        request.cache_boundaries.as_slice()
    };
    let input = build_input(
        model,
        continuity,
        &calls,
        conversation,
        reasoning_request,
        instruction_count,
        boundaries,
    )?;

    let mut include: Vec<Include> = Vec::new();
    let reasoning = build_reasoning(reasoning_request);
    if include_encrypted || (reasoning_request != ReasoningRequest::Disabled && reasoning.is_some())
    {
        include.push(Include::ReasoningEncryptedContent);
    }
    if request.params.logprobs.is_some() {
        include.push(Include::MessageOutputTextLogprobs);
    }
    let prompt = ResponsesPrompt {
        continuation: options.continuation,
        model: model.model.as_str().to_owned(),
        input,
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
        text: build_text(request),
    };
    let generation = GenerationOptions {
        stream: matches!(mode, Mode::Stream(_)).then_some(true),
        store: options.store,
        include,
        max_output_tokens: request.params.max_output_tokens,
        temperature: request.params.temperature,
        top_p: request.params.top_p,
        top_logprobs: request.params.logprobs,
        prompt_cache_key: if quirks.contains(&Quirk::NoPromptCacheKey) {
            None
        } else {
            request
                .cache_key
                .as_ref()
                .map(|key| key.as_str().to_owned())
        },
    };
    prepare::finish(
        model,
        quirks,
        request,
        ResponsesBody { prompt, generation },
        mode,
    )
}

fn split_instructions(messages: &[Message]) -> (Option<String>, &[Message], usize) {
    let count = messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count();
    if count == 0 {
        return (None, messages, 0);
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
    (instructions, rest, count)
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
fn build_tools(model: &ModelRef, tools: &[ToolSpec]) -> Result<Vec<Tool>> {
    let mut out = Vec::with_capacity(tools.len());
    for tool in tools {
        if matches!(tool.kind, ToolKind::Function) {
            out.push(Tool::Function {
                kind: super::types::FunctionKind::Function,
                definition: tool.into(),
            });
        } else {
            out.push(Tool::Vendor(super::types::vendor_record(
                tool.provider_declaration(model, "responses")?.clone(),
            )?));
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
