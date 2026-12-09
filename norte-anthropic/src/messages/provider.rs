//! Correlation and normalization for vendor-executed tools shared by all Messages outputs.
use super::block::ToolUseBlock;
use norte_core::{CallId, ProviderTool, Result, StreamEvent};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ProviderCallKind {
    ServerToolUse,
    McpToolUse,
}
#[derive(Deserialize)]
struct ToolOutput {
    tool_use_id: String,
    // Provider-executed tool output is a tagged native union specific to the tool.
    content: Value,
}
#[derive(Clone, Debug, Default)]
pub(super) struct ProviderTools(BTreeMap<String, (CallId, String)>);
impl ProviderTools {
    pub(super) fn event(&mut self, index: u32, block: &Value) -> Result<Option<StreamEvent>> {
        let Some(kind) = norte_core::wire::opt_str(block, "type") else {
            return Ok(None);
        };
        if matches!(kind, "server_tool_use" | "mcp_tool_use") {
            let call = ToolUseBlock::<ProviderCallKind>::deserialize(block)?;
            let name = call.name;
            let call_id = CallId::new();
            self.0.insert(call.id, (call_id, name.clone()));
            return Ok(Some(StreamEvent::ProviderToolCall {
                index,
                call_id,
                tool: ProviderTool {
                    namespace: "anthropic".to_owned(),
                    name,
                },
                input: call.input,
            }));
        }
        if !kind.ends_with("_tool_result") {
            return Ok(None);
        }
        let result = ToolOutput::deserialize(block)?;
        let (call_id, name) = self
            .0
            .get(&result.tool_use_id)
            .cloned()
            .unwrap_or_else(|| (CallId::new(), provider_result_tool(kind).to_owned()));
        Ok(Some(StreamEvent::ProviderToolResult {
            index,
            call_id,
            tool: ProviderTool {
                namespace: "anthropic".to_owned(),
                name,
            },
            output: result.content,
            citations: Vec::new(),
        }))
    }
}
/// The neutral tool name for a provider result block when the producing call is
/// not known (the call usually precedes it and supplies the real name).
fn provider_result_tool(kind: &str) -> &str {
    match kind {
        "web_search_tool_result" => "web_search",
        "web_fetch_tool_result" => "web_fetch",
        "code_execution_tool_result" => "code_execution",
        "bash_code_execution_tool_result" => "bash_code_execution",
        "text_editor_code_execution_tool_result" => "text_editor_code_execution",
        "mcp_tool_result" => "mcp",
        other => other,
    }
}
