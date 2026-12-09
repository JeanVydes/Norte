//! Reading a chunk's side data and the errors the stream reports.
//!
//! The probabilities of one text delta are informational (the accumulator drops
//! the event); a failed response and a bare error event both become the
//! provider error the host sees.

use norte_core::{Error, StreamEvent, TokenLogprob};
use serde_json::Value;

use crate::stream_shared::{provider_error, token_logprob};

/// Surfaces the probabilities the vendor reported for one output-text delta
/// (FR-LP-3). Informational: the accumulator drops the event, so nothing here
/// reaches the committed message.
pub(super) fn logprobs_event(value: &Value, index: u32) -> Option<StreamEvent> {
    let entries: Vec<TokenLogprob> = value.as_array()?.iter().filter_map(token_logprob).collect();
    (!entries.is_empty()).then_some(StreamEvent::Logprobs { index, entries })
}

pub(super) fn failed_error(value: &Value) -> Error {
    let response = value.get("response").unwrap_or(value);
    let error = response.get("error").unwrap_or(response);
    let message = norte_core::wire::opt_str(error, "message").unwrap_or("openai response failed");
    provider_error(message, norte_core::wire::opt_str(error, "code"))
}

pub(super) fn stream_error(value: &Value) -> Error {
    provider_error(
        norte_core::wire::opt_str(value, "message").unwrap_or("openai stream error"),
        norte_core::wire::opt_str(value, "code"),
    )
}
