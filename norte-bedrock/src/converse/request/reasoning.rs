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
//!
//! Replay is decided by the adapter's policy ([`ReplayDecision`]), not by the
//! presence of a token: a token of another model is dropped even when the
//! block could be decoded, and a token the policy blocks is an error the host
//! sees rather than a request that silently loses its reasoning.

use norte_core::{
    ContinuityAdapter, Error, Message, ModelRef, ReasoningPart, ReplayDecision, Result,
};

use super::super::types::messages::ContentBlock;
use super::super::types::tools::{ReasoningContent, ReasoningText};
use crate::continuity::{BedrockContinuity, BedrockContinuityPayload};

/// The block `reasoning` replays into, if it may be replayed at all.
///
/// # Errors
///
/// Returns the reason when the policy blocks the replay.
pub(super) fn replay(
    model: &ModelRef,
    continuity: &BedrockContinuity,
    history: &[Message],
    reasoning: &ReasoningPart,
) -> Result<Option<ContentBlock>> {
    let Some(token) = &reasoning.continuity else {
        return Ok(None);
    };
    match continuity.replay(model, history, token) {
        ReplayDecision::Replay => {}
        ReplayDecision::Block(reason) => return Err(Error::ContinuityBlocked(reason)),
        // A downgrade would have to say what the reasoning becomes when it
        // cannot be sent as it is; this wire has no honest downgrade for a
        // signed block, so it is a refusal, not a guess.
        ReplayDecision::Downgrade(_) => {
            return Err(Error::ContinuityBlocked(
                "this wire cannot downgrade signed reasoning".to_owned(),
            ));
        }
        // `Drop`, and a decision a future core adds: sending nothing is the
        // only answer that cannot be wrong about material the policy did not
        // approve.
        _ => return Ok(None),
    }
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
