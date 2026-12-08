//! Parsing of one Server-Sent Events block into an MCP message.

use serde_json::Value;

use crate::error::McpResult;
use crate::jsonrpc::Message;

/// One parsed SSE event: its id, its type and its data lines.
#[derive(Default)]
pub(super) struct SseEvent {
    id: Option<String>,
    data: Vec<String>,
}

impl SseEvent {
    /// Fills the event from one block, returning the id it carried.
    pub(super) fn parse(&mut self, block: &str) -> Option<String> {
        for line in block.lines() {
            let line = line.trim_end();
            if let Some(value) = line.strip_prefix("id:") {
                self.id = Some(value.trim().to_owned());
            } else if let Some(value) = line.strip_prefix("data:") {
                self.data.push(value.trim_start().to_owned());
            }
            // `event:` names the type; MCP carries its own `method`, so it is
            // not needed here, and a comment line starts with a colon.
        }
        self.id.clone()
    }

    /// The message the event carries, when it carries one.
    pub(super) fn into_message(self) -> McpResult<Option<Message>> {
        if self.data.is_empty() {
            return Ok(None);
        }
        let joined = self.data.join("\n");
        if joined.trim().is_empty() {
            return Ok(None);
        }
        let value: Value = serde_json::from_str(&joined)?;
        Message::from_value(value).map(Some)
    }
}
