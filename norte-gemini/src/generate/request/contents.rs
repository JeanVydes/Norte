//! The `contents` of a request: the conversation, its parts and the vendor
//! parts continuity replay restores.

use norte_core::wire::{base64_encode, opt_str};
use norte_core::{
    CallId, ContinuityAdapter, Error, MediaPart, MediaSource, Message, ModelRef, Part,
    ReasoningRequest, ReplayDecision, Result, Role,
};
use serde_json::Value;

use crate::continuity::GeminiContinuity;

use super::super::content::{Blob, Content, FileReference, FunctionCall};
use super::types::{
    ContentRole, FileData, FunctionCallPart, FunctionResponse, FunctionResponsePart,
    FunctionResponsePayload, InlineData, TextPart, WirePart,
};

pub(super) fn instruction_count(messages: &[Message]) -> usize {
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
pub(super) fn build_contents(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    names: &CallNames,
    messages: &[Message],
    reasoning_request: Option<ReasoningRequest>,
) -> Result<Vec<Content<ContentRole, WirePart>>> {
    let mut out: Vec<Content<ContentRole, WirePart>> = Vec::new();
    for message in messages {
        let role = if matches!(message.role, Role::Assistant) {
            ContentRole::Model
        } else {
            ContentRole::User
        };
        let mut parts = Vec::new();
        for part in &message.parts {
            push_part(
                model,
                continuity,
                messages,
                reasoning_request,
                names,
                part,
                &mut parts,
            )?;
        }
        push_content(role, parts, &mut out);
    }
    Ok(out)
}

fn push_content(
    role: ContentRole,
    parts: Vec<WirePart>,
    out: &mut Vec<Content<ContentRole, WirePart>>,
) {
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
    history: &[Message],
    reasoning_request: Option<ReasoningRequest>,
    names: &CallNames,
    part: &norte_core::Part,
    out: &mut Vec<WirePart>,
) -> Result<()> {
    match part {
        norte_core::Part::Reasoning(reasoning) => {
            if reasoning_request != Some(ReasoningRequest::Disabled) {
                replay(
                    model,
                    continuity,
                    history,
                    reasoning.continuity.as_ref(),
                    out,
                )?;
            }
        }
        norte_core::Part::Text(text) => {
            if !replay(model, continuity, history, text.continuity.as_ref(), out)? {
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
            if !replay(model, continuity, history, call.continuity.as_ref(), out)? {
                out.push(WirePart::FunctionCall(FunctionCallPart {
                    function_call: FunctionCall {
                        name: call.name.to_string(),
                        args: Some(call.arguments.clone()),
                        id: None,
                        extra: serde_json::Map::new(),
                    },
                }));
            }
        }
        norte_core::Part::ToolResult(result) => out.push(tool_response(model, names, result)?),
        norte_core::Part::ProviderToolCall(call) => {
            replay(model, continuity, history, call.continuity.as_ref(), out)?;
        }
        norte_core::Part::ProviderToolResult(result) => {
            replay(model, continuity, history, result.continuity.as_ref(), out)?;
        }
        norte_core::Part::Extension(extension) if extension.namespace.starts_with("google") => {
            out.push(WirePart::Vendor(extension.data.clone()));
        }
        _ => {}
    }
    Ok(())
}

/// Evaluates `continuity.replay()` and appends the vendor part only on
/// [`ReplayDecision::Replay`], returning `true` when emitted.
///
/// # Errors
///
/// Returns [`Error::ContinuityBlocked`] when the adapter blocks replay, or a
/// codec error when an accepted payload is not valid `JSON`.
fn replay(
    model: &ModelRef,
    continuity: &GeminiContinuity,
    history: &[Message],
    token: Option<&norte_core::ContinuityToken>,
    out: &mut Vec<WirePart>,
) -> Result<bool> {
    let Some(token) = token else {
        return Ok(false);
    };
    match continuity.replay(model, history, token) {
        ReplayDecision::Replay => {
            out.push(WirePart::Vendor(continuity.decode(token)?));
            Ok(true)
        }
        ReplayDecision::Drop => Ok(false),
        ReplayDecision::Block(reason) => Err(Error::ContinuityBlocked(reason)),
        _ => Err(Error::ContinuityBlocked(
            "gemini continuity: unsupported replay decision".to_owned(),
        )),
    }
}

pub(super) type CallNames = std::collections::BTreeMap<CallId, String>;

pub(super) fn call_names(continuity: &GeminiContinuity, messages: &[Message]) -> CallNames {
    let mut names = CallNames::new();
    for message in messages {
        for part in &message.parts {
            let Part::ToolCall(call) = part else {
                continue;
            };
            let decoded_name = call
                .continuity
                .as_ref()
                .and_then(|token| continuity.decode(token).ok())
                .and_then(|value| {
                    opt_str(&value, "name").map(ToOwned::to_owned).or_else(|| {
                        value
                            .get("functionCall")
                            .and_then(|fc| opt_str(fc, "name"))
                            .map(ToOwned::to_owned)
                    })
                });
            let name = decoded_name.unwrap_or_else(|| call.name.as_str().to_owned());
            names.insert(call.call_id, name);
        }
    }
    names
}

fn tool_response(
    model: &ModelRef,
    names: &CallNames,
    result: &norte_core::ToolResultPart,
) -> Result<WirePart> {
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
                file_uri: reference.reference.inference_uri.clone().ok_or_else(||
                    Error::InvalidInput("gemini: a provider file needs its inference URI; retrieve its metadata first".to_owned())
                )?,
            },
        })),
        _ => Err(Error::InvalidInput(
            "gemini: a media part is still stored as a blob; configure a MediaAdapter".to_owned(),
        )),
    }
}

#[cfg(test)]
#[path = "contents_tests.rs"]
mod file_reference_tests;
