//! The `input` field of an embeddings request.
//!
//! This wire takes text only: one string when there is one input, an array of
//! strings otherwise, which is the shape the API documents. Any other part is a
//! typed error rather than a dropped one, and an empty input is refused before
//! the vendor rejects it.

use norte_core::{EmbeddingRequest, Error, Part, Result};
use serde_json::Value;

/// The `input` value for `request`.
///
/// # Errors
///
/// Returns an input error for a part that is not text, or for a request with no
/// input at all.
pub(super) fn inputs(request: &EmbeddingRequest) -> Result<Value> {
    let mut texts = Vec::with_capacity(request.inputs.len());
    for input in &request.inputs {
        let mut text = String::new();
        for part in input {
            match part {
                Part::Text(part) => text.push_str(&part.text),
                Part::Refusal(part) => text.push_str(&part.text),
                other => {
                    return Err(Error::InvalidInput(format!(
                        "openai embeddings take text only, not {}",
                        kind(other)
                    )));
                }
            }
        }
        if text.is_empty() {
            return Err(Error::InvalidInput(
                "openai embeddings refuse an empty input".to_owned(),
            ));
        }
        texts.push(text);
    }
    if texts.is_empty() {
        return Err(Error::InvalidInput(
            "openai embeddings need at least one input".to_owned(),
        ));
    }
    if texts.len() == 1 {
        return Ok(Value::String(texts.remove(0)));
    }
    Ok(Value::Array(texts.into_iter().map(Value::String).collect()))
}

/// The name of a part in an error, so the caller learns what was refused.
fn kind(part: &Part) -> &'static str {
    match part {
        Part::Media(_) => "media",
        Part::ToolCall(_) => "a tool call",
        Part::ToolResult(_) => "a tool result",
        Part::Reasoning(_) => "reasoning",
        _ => "that part",
    }
}
