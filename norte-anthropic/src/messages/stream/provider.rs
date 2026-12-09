//! The provider-executed blocks: server and MCP tool calls, and their results.

use norte_core::{CallId, Result, StreamEvent};
use serde_json::Value;

use super::decoder::Decoder;
use crate::messages::block::CallBinding;

impl Decoder {
    pub(super) fn tool_use(&mut self, index: u32, block: &Value) -> Result<Vec<StreamEvent>> {
        let call_id = CallId::new();
        self.calls.insert(index, call_id);
        let name = norte_core::wire::opt_str(block, "name")
            .unwrap_or_default()
            .to_owned();
        let mut events = vec![StreamEvent::ToolCallStart {
            index,
            call_id,
            name,
        }];
        if let Some(vendor) = norte_core::wire::opt_str(block, "id") {
            events.push(StreamEvent::Continuity {
                index,
                fragment: self.continuity.fragment(&CallBinding {
                    tool_use_id: vendor,
                })?,
            });
        }
        Ok(events)
    }
}
