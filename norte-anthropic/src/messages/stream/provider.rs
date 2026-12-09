//! The provider-executed blocks: server and MCP tool calls, and their results.

use norte_core::{CallId, ProviderTool, Result, StreamEvent};
use serde_json::Value;

use super::decoder::Decoder;
use super::values::provider_result_tool;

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
                fragment: self
                    .continuity
                    .fragment(&serde_json::json!({ "tool_use_id": vendor }))?,
            });
        }
        Ok(events)
    }

    /// Maps a provider-executed block (`server_tool_use` / `mcp_tool_use` and the
    /// `*_tool_result` families) onto a typed event. The verbatim block is still
    /// carried as a continuity fragment, so replay stays byte-exact (FR-ADP-3).
    pub(super) fn provider_event(&mut self, index: u32, block: &Value) -> Option<StreamEvent> {
        let kind = norte_core::wire::opt_str(block, "type")?;
        if matches!(kind, "server_tool_use" | "mcp_tool_use") {
            let name = norte_core::wire::opt_str(block, "name")
                .unwrap_or_default()
                .to_owned();
            let call_id = CallId::new();
            if let Some(vendor) = norte_core::wire::opt_str(block, "id") {
                self.vendor_tools
                    .insert(vendor.to_owned(), (call_id, name.clone()));
            }
            return Some(StreamEvent::ProviderToolCall {
                index,
                call_id,
                tool: ProviderTool {
                    namespace: "anthropic".to_owned(),
                    name,
                },
                input: block.get("input").cloned().unwrap_or(Value::Null),
            });
        }
        if !kind.ends_with("_tool_result") {
            return None;
        }
        let (call_id, name) = norte_core::wire::opt_str(block, "tool_use_id")
            .and_then(|vendor| self.vendor_tools.get(vendor).cloned())
            .unwrap_or_else(|| (CallId::new(), provider_result_tool(kind).to_owned()));
        Some(StreamEvent::ProviderToolResult {
            index,
            call_id,
            tool: ProviderTool {
                namespace: "anthropic".to_owned(),
                name,
            },
            output: block
                .get("content")
                .cloned()
                .unwrap_or_else(|| block.clone()),
            citations: Vec::new(),
        })
    }
}
