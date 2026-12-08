//! Opening a block: what a start says it is, and what a delta may open.
//!
//! `ConverseStream` documents `contentBlockStart` mainly for tool use; text and
//! reasoning open implicitly with their first delta. Either way a block has one
//! kind for its whole life: a start for an index that is open or closed is a
//! broken stream, and a delta of another kind for an open block is refused by
//! the kind's own handler.

use norte_core::{CallId, Result, StreamEvent};

use super::values::citation_of;
use super::{BlockState, Decoder, kind_of};
use crate::converse::types::events::Member;
use crate::converse::types::response::decode_error;

impl Decoder {
    /// A block start: the one member that names a tool the model calls, or a
    /// shape kept whole.
    pub(super) fn block_start(
        &mut self,
        start: &crate::converse::types::events::ContentBlockStart,
    ) -> Result<Vec<StreamEvent>> {
        let index = start.content_block_index;
        self.open(index)?;
        if let Some(tool) = &start.start.tool_use {
            let call_id = CallId::new();
            self.budget.tool(index, tool)?;
            self.blocks.insert(
                index,
                BlockState::ToolCall {
                    call_id,
                    vendor_id: tool.tool_use_id.clone(),
                },
            );
            return Ok(vec![StreamEvent::ToolCallStart {
                index,
                call_id,
                name: tool.name.clone(),
            }]);
        }
        if let Some(result) = &start.start.tool_result {
            self.budget.opaque(index, result, "provider tool result")?;
            self.blocks
                .insert(index, BlockState::Provider(result.clone()));
        }
        Ok(Vec::new())
    }

    /// One delta of an open block, as the one member it carries.
    pub(super) fn block_delta(
        &mut self,
        delta: &crate::converse::types::events::ContentBlockDelta,
    ) -> Result<Vec<StreamEvent>> {
        let index = delta.content_block_index;
        if self.closed.contains(&index) {
            return Err(decode_error(&format!(
                "a delta for block {index}, which already stopped"
            )));
        }
        match delta.delta.member()? {
            None => Ok(Vec::new()),
            Some(Member::Text(text)) => self.text(index, text),
            Some(Member::ToolUse(fragment)) => self.tool_input(index, fragment),
            Some(Member::Reasoning(reasoning)) => self.reasoning(index, reasoning),
            Some(Member::Citation(citation)) => Ok(vec![StreamEvent::Citation {
                index,
                citation: citation_of(citation),
            }]),
            Some(Member::Image(image)) => {
                self.open(index)?;
                self.budget.opaque(index, image, "image")?;
                self.blocks.insert(index, BlockState::Image(image.clone()));
                Ok(Vec::new())
            }
            Some(Member::ToolResult(result)) => {
                self.open(index)?;
                self.budget.opaque(index, result, "provider tool result")?;
                self.blocks
                    .insert(index, BlockState::ToolResult(result.clone()));
                Ok(Vec::new())
            }
        }
    }

    fn text(&mut self, index: u32, text: &str) -> Result<Vec<StreamEvent>> {
        let mut events = Vec::new();
        match self.blocks.get(&index) {
            Some(BlockState::Text) => {}
            Some(other) => {
                return Err(decode_error(&format!(
                    "text for block {index}, which is {}",
                    kind_of(other)
                )));
            }
            None => {
                self.open(index)?;
                self.blocks.insert(index, BlockState::Text);
                events.push(StreamEvent::TextStart { index });
            }
        }
        self.budget.grow(index, text.len(), "text")?;
        events.push(StreamEvent::TextDelta {
            index,
            text: text.to_owned(),
        });
        Ok(events)
    }

    fn tool_input(&mut self, index: u32, fragment: &str) -> Result<Vec<StreamEvent>> {
        let Some(BlockState::ToolCall { call_id, .. }) = self.blocks.get(&index) else {
            return Err(decode_error(&format!(
                "tool arguments for block {index} before its start"
            )));
        };
        let call_id = *call_id;
        self.budget.grow(index, fragment.len(), "tool arguments")?;
        Ok(vec![StreamEvent::ToolCallDelta {
            index,
            call_id,
            name: None,
            arguments: fragment.to_owned(),
        }])
    }
}
