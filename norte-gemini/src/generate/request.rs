//! Building the wire body of a `generateContent` request.
//!
//! The entry points assemble the typed body from a [`ModelRequest`]: the
//! contents come from the conversation, the tools from the declared tool list,
//! and the generation configuration from the request parameters.

use norte_core::{
    Error, Message, ModelRef, ModelRequest, ReasoningRequest, Result, splice_vendor_extensions,
};
use norte_http::Quirks;
use serde_json::Value;

use crate::WIRE_GENERATE;
use crate::continuity::GeminiContinuity;

mod config;
mod contents;
mod schema;
mod tools;
mod types;

use config::generation_config;
use contents::{build_contents, call_names, instruction_count};
use tools::{build_tools, tool_config};
use types::{GenerateBody, SystemInstruction, TextPart, WirePart};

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
        request.reasoning != ReasoningRequest::Disabled,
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
    replay_reasoning: bool,
    quirks: &Quirks,
) -> Result<Value> {
    build_body(
        model,
        continuity,
        request,
        Some(reasoning),
        replay_reasoning,
        quirks,
    )
}

/// Count the actual native generation body, including the model, rather than a prompt approximation.
pub(super) fn count_body(model: &ModelRef, mut native: Value) -> Result<Value> {
    native
        .as_object_mut()
        .ok_or_else(|| norte_core::Error::Codec("expected GenerateContent request".into()))?
        .insert("model".into(), Value::String(qualified_model(model)));
    Ok(serde_json::json!({"generateContentRequest":native}))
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
    let mut cache = build_generate(model, continuity, request, None, false, &Quirks::new())?;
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
    replay_reasoning: bool,
    quirks: &Quirks,
) -> Result<Value> {
    let body = build_generate(
        model,
        continuity,
        request,
        reasoning,
        replay_reasoning,
        quirks,
    )?;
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
    replay_reasoning: bool,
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
        contents: build_contents(model, continuity, &names, rest, replay_reasoning)?,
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

#[cfg(test)]
mod tests;
