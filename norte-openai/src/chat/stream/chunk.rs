//! Reading the parts of a chunk that are not reasoning or tool calls: the
//! probabilities, the citations and the finish reason.

use norte_core::{Citation, CitationSource, Error, FinishReason, StreamEvent, TokenLogprob};
use serde_json::Value;

use super::{REFUSAL_INDEX, TEXT_INDEX};
use crate::stream_shared::{provider_error, token_logprob};

/// Surfaces the probabilities the vendor reported for the text and refusal
/// parts of one chunk (FR-LP-3). Informational: the accumulator drops the
/// event, so nothing here reaches the committed message.
pub(super) fn push_logprobs(value: &Value, events: &mut Vec<StreamEvent>) {
    for (field, index) in [("content", TEXT_INDEX), ("refusal", REFUSAL_INDEX)] {
        let Some(entries) = value.get(field).and_then(Value::as_array) else {
            continue;
        };
        let entries: Vec<TokenLogprob> = entries.iter().filter_map(token_logprob).collect();
        if !entries.is_empty() {
            events.push(StreamEvent::Logprobs { index, entries });
        }
    }
}

/// Maps one chat-completions annotation onto the neutral [`Citation`].
pub(super) fn chat_citation(annotation: &Value) -> Option<Citation> {
    let source = match norte_core::wire::opt_str(annotation, "type")? {
        "url_citation" => {
            let body = annotation.get("url_citation")?;
            let url = norte_core::wire::opt_str(body, "url")?;
            CitationSource::Url(url.to_owned())
        }
        _ => CitationSource::Extension {
            namespace: "openai".to_owned(),
            data: annotation.clone(),
        },
    };
    let body = annotation.get("url_citation").unwrap_or(annotation);
    Some(Citation {
        source,
        title: norte_core::wire::opt_str(body, "title").map(ToOwned::to_owned),
    })
}

pub(super) fn finish_reason(reason: &str) -> FinishReason {
    match reason {
        "stop" => FinishReason::Stop,
        "length" => FinishReason::Length,
        "tool_calls" | "function_call" => FinishReason::ToolCalls,
        "content_filter" => FinishReason::ContentFilter,
        other => FinishReason::Other(other.to_owned()),
    }
}

pub(super) fn stream_error(error: &Value) -> Error {
    provider_error(
        norte_core::wire::opt_str(error, "message").unwrap_or("openai stream error"),
        norte_core::wire::opt_str(error, "code"),
    )
}
