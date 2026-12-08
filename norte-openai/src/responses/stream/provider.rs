//! The provider-executed tool items of the `Responses` stream.
//!
//! A vendor runs some tools itself (web search, file search, code interpreter,
//! MCP) and reports each as an output item. What the neutral vocabulary knows is
//! typed; the item itself is kept in continuity so a replay stays byte-exact,
//! and an item with no typed meaning stays an opaque `Extension` part.

use norte_core::{CallId, ExtensionPart, Part, ProviderTool, Result, StreamEvent};
use serde_json::Value;

/// The neutral tool name of a provider-executed item and whether it is a
/// completed execution (a result) or the invocation only (a call).
///
/// Items the host executes, or that carry no provider-tool meaning, have no
/// mapping.
pub(super) fn provider_kind(kind: &str) -> Option<(&'static str, bool)> {
    Some(match kind {
        "web_search_call" => ("web_search", false),
        "mcp_approval_request" => ("mcp_approval_request", false),
        "file_search_call" => ("file_search", true),
        "code_interpreter_call" => ("code_interpreter", true),
        "mcp_call" => ("mcp", true),
        "mcp_list_tools" => ("mcp_list_tools", true),
        _ => return None,
    })
}

/// Types a provider-executed output item while keeping the verbatim item in
/// continuity, so replay stays byte-exact (FR-ADP-3).
///
/// # Errors
///
/// Returns a codec error when the item cannot be encoded as a continuity
/// payload.
pub(super) fn provider_item(
    continuity: &crate::continuity::OpenAiContinuity,
    index: u32,
    kind: &str,
    item: &Value,
) -> Result<Vec<StreamEvent>> {
    let Some((name, is_result)) = provider_kind(kind) else {
        return Ok(vec![StreamEvent::Part {
            index,
            part: Part::Extension(ExtensionPart {
                namespace: "openai".to_owned(),
                data: item.clone(),
            }),
        }]);
    };
    let tool = ProviderTool {
        namespace: "openai".to_owned(),
        name: name.to_owned(),
    };
    let call_id = CallId::new();
    let event = if is_result {
        StreamEvent::ProviderToolResult {
            index,
            call_id,
            tool,
            output: item.clone(),
            citations: Vec::new(),
        }
    } else {
        StreamEvent::ProviderToolCall {
            index,
            call_id,
            tool,
            input: item.clone(),
        }
    };
    Ok(vec![
        StreamEvent::Continuity {
            index,
            fragment: continuity.fragment(item)?,
        },
        event,
    ])
}

/// The item an output-item event carries.
///
/// # Errors
///
/// Returns a codec error when the event has no item.
pub(super) fn item_of(value: &Value) -> Result<&Value> {
    value.get("item").ok_or_else(|| {
        norte_core::Error::Codec("openai wire: output item event has no item".to_owned())
    })
}
