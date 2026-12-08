//! Replaying a previous assistant turn's reasoning into the next request.
//!
//! A reasoning part carries the vendor's own block in its continuity token, and
//! that block is what a wire that wants its reasoning back accepts: the text
//! alone loses the signature. Whether a token is replayed at all is decided
//! before the request is built (`ReasoningReplay`), so a part that still carries
//! a token is one the wire may send.

use norte_core::Message;
use norte_http::{Quirk, Quirks};
use serde_json::Value;

use super::super::types::Reasoning;
use crate::continuity::OpenAiContinuity;

pub(super) fn assistant_reasoning(
    continuity: &OpenAiContinuity,
    quirks: &Quirks,
    message: &Message,
) -> Option<Reasoning> {
    let format = quirks.iter().find_map(|quirk| match quirk {
        Quirk::ReasoningFormat(format) => Some(format.clone()),
        _ => None,
    })?;
    let parts: Vec<&norte_core::ReasoningPart> = message
        .reasoning()
        .into_iter()
        .filter(|part| part.continuity.is_some())
        .collect();
    match format {
        norte_http::ReasoningFormat::Field { name } => {
            let text: String = parts.iter().map(|part| part.text.as_str()).collect();
            (!text.is_empty()).then_some(Reasoning::Text { field: name, text })
        }
        norte_http::ReasoningFormat::Structured { field } => {
            let blocks: Vec<Value> = parts
                .iter()
                .filter_map(|part| part.continuity.as_ref())
                .filter_map(|token| continuity.decode(token).ok())
                .collect();
            (!blocks.is_empty()).then_some(Reasoning::Blocks { field, blocks })
        }
        // Tags and content blocks carry the reasoning inside the text itself,
        // which the assistant content already holds.
        norte_http::ReasoningFormat::InlineTags { .. }
        | norte_http::ReasoningFormat::ContentBlocks { .. } => None,
    }
}
