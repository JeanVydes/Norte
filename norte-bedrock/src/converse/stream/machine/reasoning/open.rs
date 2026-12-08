//! Opening a reasoning block, and reaching its buffers while they are open.
//!
//! A reasoning block is opened by its first fragment, of whichever member:
//! `ConverseStream` documents no `contentBlockStart` for it. Its visibility is
//! decided once, at that first fragment, and a later one of the other kind is
//! refused: a block that showed its text cannot turn into a redacted one.

use norte_core::{Error, ReasoningVisibility, Result, StreamEvent};

use super::super::super::super::types::events::ReasoningDelta;
use super::super::{BlockState, Decoder};

impl Decoder {
    /// Opens block `index` as reasoning if it is not open yet, and reports the
    /// start once.
    ///
    /// # Errors
    ///
    /// Returns a decode error when the block is open as something else: a
    /// block has one kind for its whole life.
    pub(super) fn open_reasoning(
        &mut self,
        index: u32,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        if let Some(open) = self.blocks.get(&index) {
            return match open {
                BlockState::Reasoning { .. } => Ok(()),
                other => Err(Error::Codec(format!(
                    "bedrock converse stream: reasoning for block {index}, which is {}",
                    super::super::kind_of(other)
                ))),
            };
        }
        self.open(index)?;
        self.blocks.insert(
            index,
            BlockState::Reasoning {
                text: String::new(),
                signature: String::new(),
                redacted: Vec::new(),
            },
        );
        events.push(StreamEvent::ReasoningStart {
            index,
            visibility: ReasoningVisibility::Full,
        });
        Ok(())
    }

    /// The three buffers of an open reasoning block.
    pub(super) fn reasoning_of(
        &mut self,
        index: u32,
    ) -> Option<(&mut String, &mut String, &mut Vec<u8>)> {
        match self.blocks.get_mut(&index) {
            Some(BlockState::Reasoning {
                text,
                signature,
                redacted,
            }) => Some((text, signature, redacted)),
            _ => None,
        }
    }

    /// Settles the block's visibility from the first fragment it carried.
    ///
    /// # Errors
    ///
    /// Returns a decode error when a block that has visible text receives
    /// redacted content, or the reverse.
    pub(super) fn settle_visibility(&mut self, index: u32, delta: &ReasoningDelta) -> Result<()> {
        let redacted = delta.redacted_content.is_some();
        let Some(BlockState::Reasoning {
            text,
            redacted: bytes,
            ..
        }) = self.blocks.get(&index)
        else {
            return Ok(());
        };
        if redacted && !text.is_empty() {
            return Err(Error::Codec(format!(
                "bedrock converse stream: block {index} mixes reasoning text and redacted content"
            )));
        }
        if !redacted && !bytes.is_empty() {
            return Err(Error::Codec(format!(
                "bedrock converse stream: block {index} mixes redacted content and reasoning text"
            )));
        }
        Ok(())
    }
}
