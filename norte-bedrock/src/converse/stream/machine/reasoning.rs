//! The reasoning block: its three members, kept apart, and the redacted bytes
//! accumulated as bytes.
//!
//! `redactedContent` is a Smithy blob, which `restJson1` writes as base64 inside
//! `JSON`. Two fragments are two blobs, and concatenating their base64 text is
//! not the encoding of the concatenated bytes (`YQ==` and `Yg==` are `YWI=`, not
//! `YQ==Yg==`). So each fragment is decoded and its bytes are appended, and the
//! request side encodes the whole again.
//!
//! A signature is not a blob: it is an opaque string kept exactly as received,
//! with no whitespace normalized and no re-encoding.

mod open;

use norte_core::{Error, Result, StreamEvent};

use super::super::super::types::events::ReasoningDelta;
use super::Decoder;
use crate::json::base64_decode;

impl Decoder {
    /// One reasoning fragment: text, signature or redacted bytes.
    pub(super) fn reasoning(
        &mut self,
        index: u32,
        delta: &ReasoningDelta,
    ) -> Result<Vec<StreamEvent>> {
        let member = delta.member()?;
        self.settle_visibility(index, delta)?;
        let mut events = Vec::new();
        self.open_reasoning(index, &mut events)?;
        // What the fragment holds is decided and charged before the block is
        // borrowed: the budget needs `&mut self`, and the buffers are part of it.
        let fragment = match member {
            None => "",
            Some("text") => delta.text.as_deref().unwrap_or_default(),
            Some("signature") => delta.signature.as_deref().unwrap_or_default(),
            Some("redactedContent") => delta.redacted_content.as_deref().unwrap_or_default(),
            Some(other) => {
                return Err(Error::Codec(format!(
                    "bedrock converse stream: unknown reasoning member `{other}`"
                )));
            }
        };
        let redacted_bytes = match member {
            Some("redactedContent") => Some(base64_decode(fragment)?),
            _ => None,
        };
        let charged = redacted_bytes.as_ref().map_or(fragment.len(), Vec::len);
        self.budget.grow(index, charged, "reasoning")?;
        let Some((text, signature, redacted)) = self.reasoning_of(index) else {
            return Err(Error::Codec(format!(
                "bedrock converse stream: reasoning for block {index}, which is not reasoning"
            )));
        };
        match member {
            Some("text") => {
                text.push_str(fragment);
                events.push(StreamEvent::ReasoningDelta {
                    index,
                    text: fragment.to_owned(),
                });
            }
            // The signature arrives after the text and belongs to the same
            // block: it is kept beside it, never made into a second part.
            Some("signature") => signature.push_str(fragment),
            Some("redactedContent") => {
                if let Some(bytes) = redacted_bytes {
                    redacted.extend_from_slice(&bytes);
                }
            }
            _ => {}
        }
        Ok(events)
    }
}
