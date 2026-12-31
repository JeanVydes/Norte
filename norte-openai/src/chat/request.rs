//! The body of one `Chat Completions` request: the fields a request sets, and
//! the quirks that change how this wire spells them.
//!
//! Each responsibility is its own module beside this one: the messages
//! ([`messages`]), the tools and their choice ([`tools`]), the media blocks
//! ([`media`]), the vendor call ids ([`calls`]) and the quirks ([`quirks`]).

use norte_core::{Error, ModelRef, ModelRequest, Result};
use norte_http::{Quirk, Quirks};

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
pub(super) use thinking::Thinking;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Stream,
    Batch,
}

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
pub(super) fn prepare(
    model: &ModelRef,
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    request: &ModelRequest,
    replay_reasoning: bool,
    mode: Mode,
) -> Result<crate::request_extensions::Body<ChatBody>> {
    request.params.validate()?;
    let (thinking, replaces_effort) = thinking::projection(quirks, request.reasoning);
    if mode == Mode::Batch {
        crate::request_extensions::reject_stream_options(model, WIRE_CHAT, &request.extensions)?;
    }
    let (thinking, named) = if let Some(Thinking::Named(fields)) = thinking {
        // Host-defined names cannot override SDK-owned structural fields. In
        // particular, a preset must not turn a batch row back into a stream.
        for name in fields.keys() {
            if crate::request_extensions::is_stream_option(name)
                || matches!(name.as_str(), "model" | "messages")
                || (name == "prompt_cache_key" && quirks.contains(&Quirk::NoPromptCacheKey))
            {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("invalid named thinking field `{name}`"),
                });
            }
        }
        (None, Some(fields))
    } else {
        (thinking, None)
    };
    let body = ChatBody {
        model: model.model.as_str().to_owned(),
        messages: messages::build(
            model,
            continuity,
            quirks,
            &request.messages,
            replay_reasoning,
        )?,
        stream: (mode == Mode::Stream).then_some(true),
        stream_options: (mode == Mode::Stream && !quirks.contains(&Quirk::NoStreamUsage))
            .then_some(StreamOptions {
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
        thinking,
        reasoning_effort: if replaces_effort {
            None
        } else {
            quirks::effort(quirks, request.reasoning)
        },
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
                .cache_key
                .as_ref()
                .map(|key| key.as_str().to_owned())
        },
    };
    crate::request_extensions::prepare(
        body,
        model,
        WIRE_CHAT,
        &request.extensions,
        named,
        |fields| quirks::validate(model, quirks, fields),
    )
}
