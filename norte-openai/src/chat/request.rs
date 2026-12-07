use std::collections::BTreeMap;

use norte_core::{
    CallId, Error, MediaKind, MediaPart, MediaSource, Message, ModelRef, ModelRequest, Part,
    ReasoningRequest, Result, Role, SESSION_EXTENSION, ToolChoice, ToolKind, ToolResultPart,
    ToolSpec, splice_vendor_extensions,
};
use norte_http::{Quirk, Quirks};
use serde_json::Value;

use super::types::{
    AudioFormat, AudioReference, CalledFunction, ChatBody, ChatMessage, Content, ContentBlock,
    Effort, FileData, ForcedFunction, FunctionDefinition, FunctionKind, FunctionName, ImageUrl,
    InputAudio, JsonSchema, Message as WireMessage, Mode, ResponseFormat, ResponseFormatKind,
    RoleName, StreamOptions, Tool, ToolCallItem, ToolCallKind, ToolChoice as WireToolChoice,
};
use crate::WIRE_CHAT;
use crate::continuity::OpenAiContinuity;
use crate::json::{base64_encode, data_url, opt_str};

type CallIndex = BTreeMap<CallId, String>;

/// Builds the wire body for one `Chat Completions` request.
///
/// `quirks` are the host-declared deviations of the target vendor (FR-OAI-2);
/// automatic fields are omitted and explicit incompatible features are rejected,
/// including fields supplied through vendor extensions.
///
/// # Errors
///
/// Returns an error when a part cannot be expressed on this wire, for example a
/// document or a blob that no [`MediaAdapter`] resolved, or a capability error
/// when an explicit request field conflicts with a vendor quirk.
///
/// [`MediaAdapter`]: norte_core::MediaAdapter
#[allow(clippy::too_many_lines)]
pub(crate) fn build(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    request: &ModelRequest,
) -> Result<Value> {
    request.params.validate()?;
    let messages = build_messages(model, continuity, request)?;

    let body = ChatBody {
        model: model.model.as_str().to_owned(),
        messages,
        stream: true,
        stream_options: (!quirks.contains(&Quirk::NoStreamUsage)).then_some(StreamOptions {
            include_usage: true,
        }),
        tools: if request.tools.is_empty() {
            Vec::new()
        } else {
            build_tools(model, &request.tools)?
        },
        tool_choice: tool_choice(model, &request.tools, &request.params)?,
        parallel_tool_calls: (request.params.disable_parallel_tool_use == Some(true))
            .then_some(false),
        reasoning_effort: build_effort(request.reasoning),
        response_format: build_response_format(request),
        max_tokens: request.params.max_output_tokens,
        temperature: request.params.temperature,
        top_p: request.params.top_p,
        top_k: request.params.top_k,
        min_p: request.params.min_p,
        top_a: request.params.top_a,
        frequency_penalty: request.params.frequency_penalty,
        presence_penalty: request.params.presence_penalty,
        repetition_penalty: request.params.repetition_penalty,
        logit_bias: request.params.logit_bias.clone(),
        logprobs: request.params.logprobs.map(|_| true),
        top_logprobs: request.params.logprobs.filter(|top| *top > 0),
        seed: request.params.seed,
        stop: request.params.stop_sequences.clone(),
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
        .ok_or_else(|| Error::Codec("openai chat: the body is not an object".to_owned()))?;
    splice_vendor_extensions(model, WIRE_CHAT, &request.extensions, body)?;
    validate_quirks(model, quirks, body)?;
    Ok(Value::Object(body.clone()))
}

fn validate_quirks(
    model: &ModelRef,
    quirks: &Quirks,
    body: &serde_json::Map<String, Value>,
) -> Result<()> {
    // Check the completed body so vendor extensions cannot bypass restrictions.
    for (quirk, field) in [
        (Quirk::NoStreamUsage, "stream_options"),
        (Quirk::NoPromptCacheKey, "prompt_cache_key"),
    ] {
        if quirks.contains(&quirk) && body.contains_key(field) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("`{field}` (the vendor declares {quirk:?})"),
            });
        }
    }
    Ok(())
}

/// Renders the neutral conversation as the wire's message array.
///
/// Most local chat templates accept a single system message at position 0,
/// while the neutral conversation may carry several instructions. Coalesce the
/// leading run; a mid-run instruction keeps its own system message, which the
/// reference wire does accept.
///
/// # Errors
///
/// Returns a capability error when a message cannot be expressed on the chat
/// wire, such as media inside a tool result.
fn build_messages(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    request: &ModelRequest,
) -> Result<Vec<WireMessage>> {
    let calls = call_index(continuity, &request.messages);
    let mut messages = Vec::new();
    let instructions = request
        .messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count();
    let (leading, rest) = request
        .messages
        .split_at(instructions.min(request.messages.len()));
    if instructions > 0 {
        let text = leading
            .iter()
            .map(Message::text)
            .collect::<Vec<_>>()
            .join("\n\n");
        if !text.is_empty() {
            messages.push(WireMessage::Chat(ChatMessage {
                role: RoleName::System,
                content: Content::Text(text),
                refusal: None,
                audio: None,
                tool_calls: Vec::new(),
                tool_call_id: None,
            }));
        }
    }
    for message in rest {
        push_message(&calls, model, message, &mut messages)?;
    }
    Ok(messages)
}

fn build_effort(request: ReasoningRequest) -> Option<Effort> {
    match request {
        // The catalogues that accept off spell it as an effort called `none`.
        ReasoningRequest::Disabled => Some(Effort::None),
        ReasoningRequest::Effort(effort) => Some(Effort::Level(effort)),
        _ => None,
    }
}

fn build_response_format(request: &ModelRequest) -> Option<ResponseFormat> {
    let schema = request.params.output_schema.clone()?;
    Some(ResponseFormat {
        kind: ResponseFormatKind::JsonSchema,
        json_schema: JsonSchema {
            name: "output".to_owned(),
            schema,
            strict: true,
        },
    })
}

/// Wraps the function tools for the wire.
///
/// # Errors
///
/// Returns [`Error::Capability`] for a tool kind this wire cannot express, so a
/// non-function tool is never silently dropped (Section 12 preamble).
fn build_tools(model: &ModelRef, tools: &[ToolSpec]) -> Result<Vec<Tool>> {
    let mut out = Vec::with_capacity(tools.len());
    for tool in tools {
        if !matches!(tool.kind, ToolKind::Function) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("tool kind {:?} on the chat completions wire", tool.kind),
            });
        }
        out.push(Tool {
            kind: super::types::ToolKind::Function,
            function: FunctionDefinition {
                name: tool.name.as_str().to_owned(),
                description: tool.description.clone(),
                parameters: tool.parameters.clone(),
                strict: false,
            },
        });
    }
    Ok(out)
}

/// The `tool_choice` of a request, in the `Chat Completions` spelling: a string
/// for the three modes and a tagged function object to force one tool.
///
/// # Errors
///
/// Returns [`Error::Capability`] when a tool is forced but no tool was declared,
/// or when the chosen tool is not among them: the vendor would reject the body,
/// and a request known to be rejected is refused here instead.
fn tool_choice(
    model: &ModelRef,
    tools: &[ToolSpec],
    params: &norte_core::GenerationParams,
) -> Result<Option<WireToolChoice>> {
    let Some(choice) = &params.tool_choice else {
        return Ok(None);
    };
    let refuse = |feature: String| Error::Capability {
        model: model.clone(),
        feature,
    };
    Ok(Some(match choice {
        ToolChoice::Auto => WireToolChoice::Mode(Mode::Auto),
        ToolChoice::None => WireToolChoice::Mode(Mode::None),
        ToolChoice::Required => WireToolChoice::Mode(Mode::Required),
        ToolChoice::Tool(name) => {
            if !tools.iter().any(|tool| tool.name == *name) {
                return Err(refuse(format!(
                    "tool choice `{name}` is not a declared tool"
                )));
            }
            WireToolChoice::Function(ForcedFunction {
                kind: FunctionKind::Function,
                function: FunctionName {
                    name: name.as_str().to_owned(),
                },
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
            index.insert(call.call_id, vendor.to_owned());
        }
    }
    index
}

fn vendor_call(calls: &CallIndex, id: CallId) -> String {
    calls.get(&id).map_or_else(|| id.to_string(), Clone::clone)
}

fn push_message(
    calls: &CallIndex,
    model: &ModelRef,
    message: &Message,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    match message.role {
        Role::Assistant => push_assistant(calls, message, out),
        Role::Tool => push_tool_results(calls, model, message, out)?,
        role => push_user(calls, model, role, message, out)?,
    }
    Ok(())
}

fn push_user(
    calls: &CallIndex,
    model: &ModelRef,
    role: Role,
    message: &Message,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    let content = user_content(message)?;
    out.push(WireMessage::Chat(ChatMessage {
        role: chat_role(role),
        content,
        refusal: None,
        audio: None,
        tool_calls: Vec::new(),
        tool_call_id: None,
    }));
    push_tool_results(calls, model, message, out)
}

/// The Chat Completions role policy (FR-ROLE-2).
///
/// `System` and `Developer` both map to the wire `system` role. The builder
/// coalesces the leading run into one message, which local templates require;
/// a mid-run instruction update stays a `system` message in sequence.
fn chat_role(role: Role) -> RoleName {
    match role {
        Role::System | Role::Developer => RoleName::System,
        _ => RoleName::User,
    }
}

fn push_assistant(calls: &CallIndex, message: &Message, out: &mut Vec<WireMessage>) {
    let text = message.text();
    let tool_calls = assistant_tool_calls(calls, message);
    let refusal: String = message
        .parts
        .iter()
        .filter_map(|part| match part {
            Part::Refusal(refusal) => Some(refusal.text.as_str()),
            _ => None,
        })
        .collect();
    out.push(WireMessage::Chat(ChatMessage {
        role: RoleName::Assistant,
        content: if text.is_empty() && !tool_calls.is_empty() {
            Content::None
        } else {
            Content::Text(text)
        },
        refusal: (!refusal.is_empty()).then_some(refusal),
        audio: assistant_audio_id(message).map(|id| AudioReference { id: id.to_owned() }),
        tool_calls,
        tool_call_id: None,
    }));
}

/// The vendor id of a previous audio response, replayed by reference.
fn assistant_audio_id(message: &Message) -> Option<&str> {
    message.parts.iter().find_map(|part| match part {
        Part::Media(media) => media
            .metadata
            .extension
            .get(super::AUDIO_ID_KEY)
            .and_then(Value::as_str),
        _ => None,
    })
}

fn assistant_tool_calls(calls: &CallIndex, message: &Message) -> Vec<ToolCallItem> {
    message
        .parts
        .iter()
        .filter_map(Part::as_tool_call)
        .map(|call| ToolCallItem {
            id: vendor_call(calls, call.call_id),
            kind: ToolCallKind::Function,
            function: CalledFunction {
                name: call.name.to_string(),
                arguments: call.arguments.to_string(),
            },
        })
        .collect()
}

fn push_tool_results(
    calls: &CallIndex,
    model: &ModelRef,
    message: &Message,
    out: &mut Vec<WireMessage>,
) -> Result<()> {
    for result in message.tool_results() {
        out.push(WireMessage::Chat(ChatMessage {
            role: RoleName::Tool,
            content: Content::Text(tool_content(model, result)?),
            refusal: None,
            audio: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(vendor_call(calls, result.call_id)),
        }));
    }
    Ok(())
}

fn tool_content(model: &ModelRef, result: &ToolResultPart) -> Result<String> {
    if result.parts.iter().any(|part| part.as_media().is_some()) {
        // A tool message on this wire carries text only. Refusing is the
        // Section 12 rule: a feature the wire cannot express is a typed error,
        // never a silent omission.
        return Err(Error::Capability {
            model: model.clone(),
            feature: "media in a tool result on the chat completions wire".to_owned(),
        });
    }
    let carries_text = result.parts.iter().any(|part| part.as_text().is_some());
    // Text is authoritative (FR-TOOL-BASH-3): the host renders the text the
    // model reads, so structured data only answers for a result that carries no
    // text at all.
    if !carries_text {
        if let Some(structured) = &result.structured {
            return Ok(structured.to_string());
        }
    }
    Ok(result.parts.iter().filter_map(Part::as_text).collect())
}

fn user_content(message: &Message) -> Result<Content> {
    let has_media = message.parts.iter().any(|part| part.as_media().is_some());
    if !has_media {
        return Ok(Content::Text(
            message.parts.iter().filter_map(Part::as_text).collect(),
        ));
    }
    let mut blocks = Vec::new();
    for part in &message.parts {
        match part {
            Part::Text(text) => blocks.push(ContentBlock::Text {
                text: text.text.clone(),
            }),
            Part::Refusal(refusal) => blocks.push(ContentBlock::Text {
                text: refusal.text.clone(),
            }),
            Part::Media(media) => blocks.push(media_block(media)?),
            _ => {}
        }
    }
    Ok(Content::Blocks(blocks))
}

fn media_block(media: &MediaPart) -> Result<ContentBlock> {
    match media.kind {
        MediaKind::Image => image_block(media),
        MediaKind::Audio => audio_block(media),
        MediaKind::Document => file_block(media),
        _ => Err(Error::InvalidInput(
            "openai chat: only image, audio and document media are supported on this wire"
                .to_owned(),
        )),
    }
}

fn image_block(media: &MediaPart) -> Result<ContentBlock> {
    let url = match &media.source {
        MediaSource::Inline(bytes) => data_url(media.mime.as_str(), bytes),
        MediaSource::Url(url) => url.clone(),
        _ => {
            return Err(Error::InvalidInput(
                "openai chat: image must be inline bytes or a URL".to_owned(),
            ));
        }
    };
    Ok(ContentBlock::ImageUrl {
        image_url: ImageUrl { url },
    })
}

/// Audio input is carried inline as `input_audio`; the vendor accepts only the
/// `wav` and `mp3` formats, so any other audio MIME type is a typed error.
fn audio_block(media: &MediaPart) -> Result<ContentBlock> {
    let MediaSource::Inline(bytes) = &media.source else {
        return Err(Error::InvalidInput(
            "openai chat: audio must be inline bytes".to_owned(),
        ));
    };
    Ok(ContentBlock::InputAudio {
        input_audio: InputAudio {
            data: base64_encode(bytes),
            format: audio_format(media)?,
        },
    })
}

fn audio_format(media: &MediaPart) -> Result<AudioFormat> {
    match media.mime.as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" => Ok(AudioFormat::Wav),
        "audio/mpeg" | "audio/mp3" => Ok(AudioFormat::Mp3),
        other => Err(Error::InvalidInput(format!(
            "openai chat: unsupported audio format {other}"
        ))),
    }
}

/// Documents travel as a `file` part; the vendor accepts inline data or an
/// uploaded file id, but not a bare URL.
fn file_block(media: &MediaPart) -> Result<ContentBlock> {
    let (file_data, file_id) = match &media.source {
        MediaSource::Inline(bytes) => (Some(data_url(media.mime.as_str(), bytes)), None),
        MediaSource::ProviderFile(reference) => (None, Some(reference.file_id.clone())),
        _ => {
            return Err(Error::InvalidInput(
                "openai chat: document must be inline bytes or a provider file".to_owned(),
            ));
        }
    };
    Ok(ContentBlock::File {
        file: FileData {
            filename: filename(media),
            file_data,
            file_id,
        },
    })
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
