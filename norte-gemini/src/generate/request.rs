use norte_core::{
    CallId, Error, MediaPart, MediaSource, Message, ModelRef, ModelRequest, Part, ReasoningEffort,
    ReasoningRequest, Result, Role, ToolChoice, ToolKind, ToolResultPart, ToolSpec,
    splice_vendor_extensions,
};
use norte_http::{Quirk, Quirks};
use serde_json::Value;

use crate::WIRE_GENERATE;
use crate::continuity::GeminiContinuity;
use crate::json::{base64_encode, opt_str};

mod schema;

use schema::gemini_schema;

mod types;

use types::{
    Blob, Content, ContentRole, FileData, FileReference, FunctionCall, FunctionCallPart,
    FunctionCallingConfig, FunctionCallingMode, FunctionDeclaration, FunctionDeclarations,
    FunctionResponse, FunctionResponsePart, FunctionResponsePayload, GenerateBody,
    GenerationConfig, InlineData, ResponseMimeType, SystemInstruction, TextPart, ThinkingConfig,
    ThinkingLevel, Tool, ToolConfig, WirePart,
};

/// Builds the wire body for one `generateContent` request.
///
/// # Errors
///
/// Returns an error when a part cannot be expressed on this wire, for example a
/// blob that no [`MediaAdapter`] resolved.
///
/// [`MediaAdapter`]: norte_core::MediaAdapter
#[cfg(test)]
pub(crate) fn build(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    request: &ModelRequest,
) -> Result<Value> {
    build_with_quirks(
        model,
        continuity,
        request,
        request.reasoning,
        &Quirks::new(),
    )
}

/// Builds the wire body honouring the quirks the host declared.
///
/// # Errors
///
/// Returns an error when a part cannot be expressed on this wire.
pub(crate) fn build_with_quirks(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    request: &ModelRequest,
    reasoning: ReasoningRequest,
    quirks: &Quirks,
) -> Result<Value> {
    build_body(model, continuity, request, Some(reasoning), quirks)
}

/// Builds the wire body for a `countTokens` call, which accepts the prompt but
/// no generation configuration.
///
/// # Errors
///
/// Returns an error when a part cannot be expressed on this wire.
pub(crate) fn build_count(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    request: &ModelRequest,
) -> Result<Value> {
    build_body(model, continuity, request, None, &Quirks::new())
}

/// Builds the wire body that creates an explicit cached content: the prompt
/// (system instruction, contents and tools) plus the resource `model` and
/// `ttl`. It deliberately carries no generation configuration.
///
/// # Errors
///
/// Returns an error when a part cannot be expressed on this wire.
pub(crate) fn build_cache(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    request: &ModelRequest,
    ttl: &str,
) -> Result<Value> {
    let mut cache = build_generate(model, continuity, request, None, &Quirks::new())?;
    cache.model = Some(qualified_model(model));
    cache.ttl = Some(ttl.to_owned());
    to_value(&cache)
}

/// The fully qualified `models/...` resource name a request body requires.
fn qualified_model(model: &ModelRef) -> String {
    let name = model.model.as_str();
    if name.starts_with("models/") {
        name.to_owned()
    } else {
        format!("models/{name}")
    }
}

fn build_body(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    request: &ModelRequest,
    reasoning: Option<ReasoningRequest>,
    quirks: &Quirks,
) -> Result<Value> {
    let body = build_generate(model, continuity, request, reasoning, quirks)?;
    let mut body = to_value(&body)?;
    let object = body
        .as_object_mut()
        .ok_or_else(|| Error::Codec("gemini wire: the body is not an object".to_owned()))?;
    splice_vendor_extensions(model, WIRE_GENERATE, &request.extensions, object)?;
    Ok(Value::Object(object.clone()))
}

/// The typed body, before it becomes the `JSON` value a transport sends.
fn build_generate(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    request: &ModelRequest,
    reasoning: Option<ReasoningRequest>,
    quirks: &Quirks,
) -> Result<GenerateBody> {
    if reasoning.is_some() {
        request.params.validate()?;
    }
    let instructions = instruction_count(&request.messages);
    let names = call_names(continuity, &request.messages);

    let (leading, rest) = request
        .messages
        .split_at(instructions.min(request.messages.len()));
    let system = if instructions > 0 {
        let text: Vec<String> = leading
            .iter()
            .map(Message::text)
            .filter(|text| !text.is_empty())
            .collect();
        (!text.is_empty()).then(|| SystemInstruction {
            parts: vec![WirePart::Text(TextPart {
                text: text.join("\n\n"),
            })],
        })
    } else {
        None
    };
    let body = GenerateBody {
        model: None,
        ttl: None,
        system_instruction: system,
        contents: build_contents(model, continuity, &names, rest)?,
        tools: if request.tools.is_empty() {
            Vec::new()
        } else {
            build_tools(model, &request.tools)?
        },
        tool_config: tool_config(model, &request.tools, &request.params)?,
        generation_config: reasoning.map(|reasoning| generation_config(request, reasoning, quirks)),
    };
    Ok(body)
}

/// Serializes a typed body into the `JSON` value the transport sends.
fn to_value<T: serde::Serialize>(body: &T) -> Result<Value> {
    Ok(serde_json::to_value(body)?)
}

fn instruction_count(messages: &[Message]) -> usize {
    messages
        .iter()
        .take_while(|message| message.role.is_instruction())
        .count()
}

/// The Gemini role policy (FR-ROLE-2).
///
/// Leading `System`/`Developer` messages become `systemInstruction`. A
/// `System`/`Developer` message that appears mid-conversation is rendered as a
/// `user` content and merged with an adjacent `user` content, since Gemini's
/// `contents` only knows the `user` and `model` roles. This is how a mid-run
/// instruction update reaches the model.
fn build_contents(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    names: &CallNames,
    messages: &[Message],
) -> Result<Vec<Content>> {
    let mut out: Vec<Content> = Vec::new();
    for message in messages {
        let role = if matches!(message.role, Role::Assistant) {
            ContentRole::Model
        } else {
            ContentRole::User
        };
        let mut parts = Vec::new();
        for part in &message.parts {
            push_part(model, continuity, names, part, &mut parts)?;
        }
        push_content(role, parts, &mut out);
    }
    Ok(out)
}

fn push_content(role: ContentRole, parts: Vec<WirePart>, out: &mut Vec<Content>) {
    if parts.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.role == role {
            last.parts.extend(parts);
            return;
        }
    }
    out.push(Content { role, parts });
}

fn push_part(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    names: &CallNames,
    part: &norte_core::Part,
    out: &mut Vec<WirePart>,
) -> Result<()> {
    match part {
        norte_core::Part::Reasoning(reasoning) => {
            replay(continuity, reasoning.continuity.as_ref(), out)?;
        }
        norte_core::Part::Text(text) => {
            if !replay(continuity, text.continuity.as_ref(), out)? {
                out.push(WirePart::Text(TextPart {
                    text: text.text.clone(),
                }));
            }
        }
        norte_core::Part::Refusal(refusal) => out.push(WirePart::Text(TextPart {
            text: refusal.text.clone(),
        })),
        norte_core::Part::Media(media) => out.push(media_part(media)?),
        norte_core::Part::ToolCall(call) => {
            if !replay(continuity, call.continuity.as_ref(), out)? {
                out.push(WirePart::FunctionCall(FunctionCallPart {
                    function_call: FunctionCall {
                        name: call.name.to_string(),
                        args: call.arguments.clone(),
                    },
                }));
            }
        }
        norte_core::Part::ToolResult(result) => out.push(tool_response(model, names, result)?),
        norte_core::Part::ProviderToolCall(call) => {
            replay(continuity, call.continuity.as_ref(), out)?;
        }
        norte_core::Part::ProviderToolResult(result) => {
            replay(continuity, result.continuity.as_ref(), out)?;
        }
        norte_core::Part::Extension(extension) if extension.namespace.starts_with("google") => {
            out.push(WirePart::Vendor(extension.data.clone()));
        }
        _ => {}
    }
    Ok(())
}

/// Appends the vendor part a continuity token carries, telling the caller
/// whether it did.
///
/// # Errors
///
/// Returns a codec error when the payload is not valid `JSON`.
fn replay(
    continuity: &GeminiContinuity,
    token: Option<&norte_core::ContinuityToken>,
    out: &mut Vec<WirePart>,
) -> Result<bool> {
    let Some(token) = token else {
        return Ok(false);
    };
    out.push(WirePart::Vendor(continuity.decode(token)?));
    Ok(true)
}

type CallNames = std::collections::BTreeMap<CallId, String>;

fn call_names(continuity: &GeminiContinuity, messages: &[Message]) -> CallNames {
    let mut names = CallNames::new();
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
            let name = opt_str(&value, "name")
                .map(ToOwned::to_owned)
                .or_else(|| {
                    value
                        .get("functionCall")
                        .and_then(|call| opt_str(call, "name"))
                        .map(ToOwned::to_owned)
                })
                .unwrap_or_else(|| call.name.as_str().to_owned());
            names.insert(call.call_id, name);
        }
    }
    names
}

fn tool_response(model: &ModelRef, names: &CallNames, result: &ToolResultPart) -> Result<WirePart> {
    let name = names
        .get(&result.call_id)
        .cloned()
        .unwrap_or_else(|| result.call_id.to_string());
    let text: String = result.parts.iter().filter_map(Part::as_text).collect();
    let carries_text = result.parts.iter().any(|part| part.as_text().is_some());
    // Text is authoritative (FR-TOOL-BASH-3): the host renders the text the
    // model reads, so structured data only answers for a result that carries no
    // text at all.
    // The response is an object the model reads: the vendor wraps whatever a
    // call returns under `result`, text or structured alike.
    let response = FunctionResponsePayload {
        result: match (carries_text, &result.structured) {
            (false, Some(structured)) => structured.clone(),
            _ => Value::String(text),
        },
    };
    let mut media = Vec::new();
    for part in &result.parts {
        let norte_core::Part::Media(media_part) = part else {
            continue;
        };
        match &media_part.source {
            MediaSource::Inline(bytes) => media.push(WirePart::InlineData(InlineData {
                inline_data: Blob {
                    mime_type: media_part.mime.as_str().to_owned(),
                    data: base64_encode(bytes),
                },
            })),
            MediaSource::Blob(_) => {
                return Err(Error::InvalidInput(
                    "gemini: a media part is still stored as a blob; configure a MediaAdapter"
                        .to_owned(),
                ));
            }
            _ => {
                // A function response part only carries inline bytes on this
                // wire; a URL or a vendor file is a typed capability error
                // rather than a silent omission.
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: "media from a URL or provider file in a tool result on the \
                              generateContent wire"
                        .to_owned(),
                });
            }
        }
    }
    Ok(WirePart::FunctionResponse(FunctionResponsePart {
        function_response: FunctionResponse {
            name,
            response,
            parts: media,
        },
    }))
}

fn media_part(media: &MediaPart) -> Result<WirePart> {
    let mime = media.mime.as_str().to_owned();
    match &media.source {
        MediaSource::Inline(bytes) => Ok(WirePart::InlineData(InlineData {
            inline_data: Blob {
                mime_type: mime,
                data: base64_encode(bytes),
            },
        })),
        MediaSource::Url(url) => Ok(WirePart::FileData(FileData {
            file_data: FileReference {
                mime_type: mime,
                file_uri: url.clone(),
            },
        })),
        MediaSource::ProviderFile(reference) => Ok(WirePart::FileData(FileData {
            file_data: FileReference {
                mime_type: mime,
                file_uri: reference.file_id.clone(),
            },
        })),
        _ => Err(Error::InvalidInput(
            "gemini: a media part is still stored as a blob; configure a MediaAdapter".to_owned(),
        )),
    }
}

/// Builds the `tools` array entries: one `functionDeclarations` entry for the
/// host-executed functions plus one entry per provider tool.
///
/// # Errors
///
/// Returns [`Error::Capability`] for a provider tool whose declaration the host
/// omitted, so a non-function tool is never silently dropped (Section 12
/// preamble).
fn build_tools(model: &ModelRef, tools: &[ToolSpec]) -> Result<Vec<Tool>> {
    let mut declarations = Vec::new();
    let mut provider = Vec::new();
    for tool in tools {
        if matches!(tool.kind, ToolKind::Function) {
            declarations.push(FunctionDeclaration {
                name: tool.name.as_str().to_owned(),
                description: tool.description.clone(),
                parameters: gemini_schema(&tool.parameters),
            });
        } else {
            provider.push(Tool::Vendor(
                tool.provider_declaration(model, "generateContent")?.clone(),
            ));
        }
    }
    let mut out = Vec::new();
    if !declarations.is_empty() {
        out.push(Tool::Functions(FunctionDeclarations {
            function_declarations: declarations,
        }));
    }
    out.extend(provider);
    Ok(out)
}

/// The `toolConfig` of a request: Gemini spells a tool choice as a function
/// calling mode, with the allowed names beside it.
///
/// `disable_parallel_tool_use` has no Gemini equivalent, so asking for it is a
/// capability error rather than a silently ignored field.
///
/// # Errors
///
/// Returns [`Error::Capability`] when the chosen tool is not among the declared
/// ones, or when the request asks to disable parallel tool use.
fn tool_config(
    model: &ModelRef,
    tools: &[ToolSpec],
    params: &norte_core::GenerationParams,
) -> Result<Option<ToolConfig>> {
    if params.disable_parallel_tool_use == Some(true) {
        return Err(Error::Capability {
            model: model.clone(),
            feature: "disabling parallel tool use on the generateContent wire".to_owned(),
        });
    }
    let Some(choice) = &params.tool_choice else {
        return Ok(None);
    };
    let (mode, allowed) = match choice {
        ToolChoice::Auto => (FunctionCallingMode::Auto, Vec::new()),
        ToolChoice::None => (FunctionCallingMode::None, Vec::new()),
        ToolChoice::Required => (FunctionCallingMode::Any, Vec::new()),
        ToolChoice::Tool(name) => {
            if !tools.iter().any(|tool| tool.name == *name) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("tool choice `{name}` is not a declared tool"),
                });
            }
            (FunctionCallingMode::Any, vec![name.to_string()])
        }
        // A variant a future core adds: the vendor's default is the only
        // honest answer, not a guess at what it meant.
        _ => return Ok(None),
    };
    Ok(Some(ToolConfig {
        function_calling_config: FunctionCallingConfig {
            mode,
            allowed_function_names: allowed,
        },
    }))
}

fn generation_config(
    request: &ModelRequest,
    reasoning: ReasoningRequest,
    quirks: &Quirks,
) -> GenerationConfig {
    let schema = request.params.output_schema.as_ref().map(gemini_schema);
    GenerationConfig {
        temperature: request.params.temperature,
        top_p: request.params.top_p,
        top_k: request.params.top_k,
        seed: (!quirks.contains(&Quirk::NoSeed))
            .then_some(request.params.seed)
            .flatten(),
        max_output_tokens: request.params.max_output_tokens,
        stop_sequences: if quirks.contains(&Quirk::NoStopSequences) {
            Vec::new()
        } else {
            request.params.stop_sequences.clone()
        },
        response_mime_type: schema.as_ref().map(|_| ResponseMimeType::Json),
        response_schema: schema,
        thinking_config: thinking_config(reasoning),
        response_logprobs: request.params.logprobs.map(|_| true),
        logprobs: request
            .params
            .logprobs
            .filter(|top| *top > 0)
            .map(u32::from),
    }
}

fn thinking_config(request: ReasoningRequest) -> Option<ThinkingConfig> {
    match request {
        ReasoningRequest::Disabled => Some(ThinkingConfig {
            thinking_budget: Some(0),
            thinking_level: None,
            include_thoughts: None,
        }),
        ReasoningRequest::Budget(budget) => Some(ThinkingConfig {
            thinking_budget: Some(i64::from(budget)),
            thinking_level: None,
            include_thoughts: Some(true),
        }),
        ReasoningRequest::Effort(effort) => Some(ThinkingConfig {
            thinking_budget: None,
            thinking_level: Some(effort_name(effort)),
            include_thoughts: Some(true),
        }),
        // `Automatic` and any future mode leave the depth to the model.
        _ => None,
    }
}

fn effort_name(effort: ReasoningEffort) -> ThinkingLevel {
    match effort {
        ReasoningEffort::Minimal => ThinkingLevel::Minimal,
        ReasoningEffort::Low => ThinkingLevel::Low,
        // Gemini has no level above `HIGH`, so the top ends use its ceiling.
        ReasoningEffort::High | ReasoningEffort::XHigh | ReasoningEffort::Max => {
            ThinkingLevel::High
        }
        // `Medium` and any future level default to the balanced depth.
        _ => ThinkingLevel::Medium,
    }
}

#[cfg(test)]
mod tests;
