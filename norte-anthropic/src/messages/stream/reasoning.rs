//! The reasoning blocks: state, deltas, and the replayable block they settle
//! into.

use norte_core::wire::{opt_str, str_field};
use norte_core::{Result, StreamEvent};
use serde_json::Value;

use super::decoder::Decoder;
use crate::messages::block::ThinkingBlock;

#[derive(Clone, Debug)]
pub(super) struct ReasoningState {
    pub(super) text: String,
    pub(super) signature: String,
    pub(super) redacted: bool,
}

impl Decoder {
    /// Folds a thinking or signature delta into the block's state.
    pub(super) fn reasoning_delta(
        &mut self,
        index: u32,
        delta: &Value,
    ) -> Result<Vec<StreamEvent>> {
        match opt_str(delta, "type") {
            Some("thinking_delta") => {
                let text = str_field("anthropic", delta, "thinking")?.to_owned();
                if let Some(state) = self.reasoning.get_mut(&index) {
                    state.text.push_str(&text);
                }
                Ok(vec![StreamEvent::ReasoningDelta { index, text }])
            }
            Some("signature_delta") => {
                let signature = str_field("anthropic", delta, "signature")?.to_owned();
                if let Some(state) = self.reasoning.get_mut(&index) {
                    if !state.redacted {
                        state.signature.push_str(&signature);
                    }
                }
                Ok(Vec::new())
            }
            _ => Ok(Vec::new()),
        }
    }

    /// The continuity event a finished reasoning block settles into, if the
    /// block was one.
    pub(super) fn reasoning_stop(&mut self, index: u32) -> Result<Option<StreamEvent>> {
        let Some(state) = self.reasoning.remove(&index) else {
            return Ok(None);
        };
        let block = if state.redacted {
            ThinkingBlock::RedactedThinking {
                data: state.signature,
            }
        } else {
            ThinkingBlock::Thinking {
                thinking: state.text,
                signature: state.signature,
            }
        };
        Ok(Some(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(&block)?,
        }))
    }
}
