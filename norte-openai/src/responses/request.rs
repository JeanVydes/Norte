use std::collections::BTreeMap;

use norte_core::{
    CallId, Error, ExtensionPart, MediaKind, MediaPart, MediaSource, Message, ModelRef,
    ModelRequest, Part, ProviderToolCallPart, ProviderToolResultPart, ReasoningPart,
    ReasoningRequest, Result, Role, SESSION_EXTENSION, ToolCallPart, ToolChoice, ToolKind,
    ToolResultPart, ToolSpec, splice_vendor_extensions,
};
use norte_http::{Quirk, Quirks};
use serde_json::{Value, json};

use crate::WIRE_RESPONSES;
use crate::continuity::OpenAiContinuity;
use crate::json::{data_url, opt_str};

use super::types::{
    CacheBreakpoint, CacheMode, ContentBlock, Effort, ForcedFunction, FormatKind, FunctionCallItem,
    FunctionCallKind, FunctionCallOutputItem, FunctionCallOutputKind, Include, InputBlock,
    InputItem, MessageBlock, MessageItem, MessageKind, OutputBlock, Reasoning, ResponsesBody,
    RoleName, Summary, TextConfig, TextFormat, ToolChoice as WireToolChoice,
};

#[derive(Clone, Debug)]
struct CallMeta {
    vendor: String,
    item: Option<String>,
}

type CallIndex = BTreeMap<CallId, CallMeta>;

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

fn call_index(continuity: &OpenAiContinuity, messages: &[Message]) -> CallIndex {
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
            let Some(vendor) = opt_str(&value, "call_id") else {
                continue;
            };
            index.insert(
                call.call_id,
                CallMeta {
                    vendor: vendor.to_owned(),
                    item: opt_str(&value, "id").map(ToOwned::to_owned),
                },
            );
        }
    }
    index
}

fn vendor_call(index: &CallIndex, id: CallId) -> String {
    index
        .get(&id)
        .map_or_else(|| id.to_string(), |meta| meta.vendor.clone())
}

fn build_input(
    continuity: &OpenAiContinuity,
    calls: &CallIndex,
    messages: &[Message],
    boundaries: &[u32],
) -> Result<Vec<InputItem>> {
    let mut items = Vec::new();
    let mut last_content: Option<(usize, usize)> = None;
    for (position, message) in messages.iter().enumerate() {
        let start = items.len();
        push_message(continuity, calls, message, &mut items)?;
        update_last_content(&items, start, &mut last_content);
        let end = u32::try_from(position.saturating_add(1)).unwrap_or(u32::MAX);
        if boundaries.contains(&end) {
            if let Some((item, block)) = last_content {
                set_breakpoint(&mut items, item, block);
            }
        }
    }
    Ok(items)
}

fn push_message(
    continuity: &OpenAiContinuity,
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
                items.push(InputItem::Vendor(data.clone()));
            }
        }
    }
    Ok(())
}

fn push_assistant(
    continuity: &OpenAiContinuity,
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
            }) => items.push(InputItem::Vendor(continuity.decode(token)?)),
            Part::ToolCall(call) => {
                items.push(InputItem::FunctionCall(tool_call_item(calls, call)));
            }
            Part::Extension(ExtensionPart { namespace, data })
                if namespace.starts_with("openai") =>
            {
                items.push(InputItem::Vendor(data.clone()));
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
            Part::Text(text) => blocks.push(ContentBlock::Input(InputBlock::InputText {
                text: text.text.clone(),
            })),
            Part::Refusal(refusal) => blocks.push(ContentBlock::Input(InputBlock::InputText {
                text: refusal.text.clone(),
            })),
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
            Part::Text(text) => Some(ContentBlock::Output(OutputBlock::OutputText {
                text: text.text.clone(),
            })),
            Part::Refusal(refusal) => Some(ContentBlock::Output(OutputBlock::Refusal {
                refusal: refusal.text.clone(),
            })),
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
                ContentBlock::Input(InputBlock::InputText {
                    text: structured.to_string(),
                }),
            );
        }
    }
    Ok(blocks)
}

fn media_block(media: &MediaPart) -> Result<ContentBlock> {
    if matches!(media.kind, MediaKind::Image) {
        image_block(media)
    } else {
        file_block(media)
    }
}

fn image_block(media: &MediaPart) -> Result<ContentBlock> {
    let (image_url, file_id) = match &media.source {
        MediaSource::Inline(bytes) => (Some(data_url(media.mime.as_str(), bytes)), None),
        MediaSource::Url(url) => (Some(url.clone()), None),
        MediaSource::ProviderFile(reference) => (None, Some(reference.file_id.clone())),
        _ => return Err(unresolved_media()),
    };
    Ok(ContentBlock::Input(InputBlock::InputImage {
        image_url,
        file_id,
    }))
}

fn file_block(media: &MediaPart) -> Result<ContentBlock> {
    let (file_data, file_url, file_id) = match &media.source {
        MediaSource::Inline(bytes) => (Some(data_url(media.mime.as_str(), bytes)), None, None),
        MediaSource::Url(url) => (None, Some(url.clone()), None),
        MediaSource::ProviderFile(reference) => (None, None, Some(reference.file_id.clone())),
        _ => return Err(unresolved_media()),
    };
    Ok(ContentBlock::Input(InputBlock::InputFile {
        filename: filename(media),
        file_data,
        file_url,
        file_id,
    }))
}

fn filename(media: &MediaPart) -> String {
    let subtype = media
        .mime
        .as_str()
        .split_once('/')
        .map_or("bin", |(_, subtype)| subtype);
    let subtype = subtype.split([';', '+']).next().unwrap_or("bin");
    format!("upload.{subtype}")
}

fn unresolved_media() -> Error {
    Error::InvalidInput(
        "openai: a media part is still stored as a blob; configure a MediaAdapter".to_owned(),
    )
}

fn update_last_content(items: &[InputItem], start: usize, last: &mut Option<(usize, usize)>) {
    let Some(tail) = items.get(start..) else {
        return;
    };
    for (offset, item) in tail.iter().enumerate() {
        let InputItem::Message(message) = item else {
            continue;
        };
        if !message.content.is_empty() {
            let block = message.content.len().saturating_sub(1);
            *last = Some((start.saturating_add(offset), block));
        }
    }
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
