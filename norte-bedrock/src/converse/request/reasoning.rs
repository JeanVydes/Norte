//! How a reasoning part becomes the block the wire replays, or nothing.
//!
//! `Converse` has one `reasoningContent` member with two shapes: the signed
//! text, which must be resent exactly as it arrived, and the redacted content,
//! which is opaque bytes and must be resent unmodified. Both come from the
//! part's continuity token, because the neutral part holds the visible text and
//! the token holds what the vendor requires back.
//!
//! A reasoning part without a token is not replayed: the wire has no field for
//! plain text reasoning of an earlier turn, and sending only the text would be
//! a signed block with its signature missing, which the provider rejects.

use norte_core::{ReasoningPart, Result};

use super::super::types::messages::ContentBlock;
use super::super::types::tools::{ReasoningContent, ReasoningText};
use crate::continuity::{BedrockContinuity, BedrockContinuityPayload};

pub(super) fn replay(
    continuity: &BedrockContinuity,
    reasoning: &ReasoningPart,
) -> Result<Option<ContentBlock>> {
    let Some(token) = &reasoning.continuity else {
        return Ok(None);
    };
    let payload = continuity.decode(token)?;
    let content = match payload {
        BedrockContinuityPayload::Reasoning {
            text,
            signature,
            redacted: None,
        } => ReasoningContent {
            reasoning_text: Some(ReasoningText {
                // The token is authoritative: it is what the provider signed.
                text: text.unwrap_or_default(),
                signature,
            }),
            redacted_content: None,
        },
        BedrockContinuityPayload::Reasoning { redacted, .. } => ReasoningContent {
            reasoning_text: None,
            redacted_content: redacted,
        },
        // A token of another kind on a reasoning part is not reasoning.
        BedrockContinuityPayload::ToolUse { .. } | BedrockContinuityPayload::Vendor(_) => {
            return Ok(None);
        }
    };
    Ok(Some(ContentBlock::reasoning(content)))
}
