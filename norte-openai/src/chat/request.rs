//! The body of one `Chat Completions` request: the fields a request sets, and
//! the quirks that change how this wire spells them.
//!
//! Each responsibility is its own module beside this one: the messages
//! ([`messages`]), the tools and their choice ([`tools`]), the media blocks
//! ([`media`]), the vendor call ids ([`calls`]) and the quirks ([`quirks`]).

use norte_core::{
    Error, ModelRef, ModelRequest, Result, SESSION_EXTENSION, splice_vendor_extensions,
};
use norte_http::{Quirk, Quirks};
use serde_json::Value;

use super::types::{ChatBody, StreamOptions};
use crate::WIRE_CHAT;
use crate::continuity::OpenAiContinuity;

mod calls;
mod calls_items;
mod media;
mod messages;
mod quirks;
mod replay;
mod thinking;
mod tools;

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
pub(crate) fn build(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    request: &ModelRequest,
) -> Result<Value> {
    request.params.validate()?;
    let body = ChatBody {
        model: model.model.as_str().to_owned(),
        messages: messages::build(model, continuity, quirks, &request.messages)?,
        stream: true,
        stream_options: (!quirks.contains(&Quirk::NoStreamUsage)).then_some(StreamOptions {
            include_usage: true,
        }),
        tools: if request.tools.is_empty() {
            Vec::new()
        } else {
            tools::build(model, &request.tools)?
        },
        tool_choice: tools::choice(model, &request.tools, &request.params)?,
        parallel_tool_calls: (request.params.disable_parallel_tool_use == Some(true))
            .then_some(false),
        reasoning_effort: quirks::effort(quirks, request.reasoning),
        response_format: tools::response_format(request.params.output_schema.as_ref()),
        output_limit: quirks::output_limit(quirks, request.params.max_output_tokens),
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
        seed: request
            .params
            .seed
            .filter(|_| !quirks.contains(&Quirk::NoSeed)),
        stop: if quirks.contains(&Quirk::NoStopSequences) {
            Vec::new()
        } else {
            request.params.stop_sequences.clone()
        },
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
    quirks::thinking(quirks, request.reasoning, body);
    splice_vendor_extensions(model, WIRE_CHAT, &request.extensions, body)?;
    quirks::validate(model, quirks, body)?;
    Ok(Value::Object(body.clone()))
}
