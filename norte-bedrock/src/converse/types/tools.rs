//! The tools of a `Converse` request, their choice, and the blocks that carry
//! their calls, results and the reasoning to replay.

use serde::Serialize;
use serde_json::Value;

/// The tools and how the model may use them.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolConfig {
    pub tools: Vec<Tool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
}

/// One tool declaration: a spec, a breakpoint, or a provider-supplied shape.
///
/// A union of one member, like a content block: a tool is exactly one of them.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Tool {
    Spec(ToolSpecMember),
    Provider(Value),
}

/// `{"toolSpec": …}`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolSpecMember {
    pub tool_spec: ToolSpec,
}

/// The declaration of one function tool.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolSpec {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub input_schema: InputSchema,
}

/// The argument schema of a function tool.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct InputSchema {
    pub json: Value,
}

/// How the model may use the tools it was given.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ToolChoice {
    Auto(AutoToolChoice),
    Any(AnyToolChoice),
    Tool(NamedToolChoice),
}

/// The model decides.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct AutoToolChoice {}

/// The model must call one of the tools.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(crate) struct AnyToolChoice {}

/// The model must call this tool.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct NamedToolChoice {
    pub name: String,
}

/// A call the model asked the host to make.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolUse {
    #[serde(rename = "toolUseId")]
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// The result of one tool call.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolResult {
    #[serde(rename = "toolUseId")]
    pub id: String,
    pub content: Vec<ToolResultContent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<ToolResultStatus>,
}

/// One element of a tool result's content.
#[derive(Clone, Debug, Serialize)]
pub(crate) enum ToolResultContent {
    #[serde(rename = "text")]
    Text(String),
    #[serde(rename = "json")]
    Json(Value),
}

/// Whether the tool succeeded, where the model accepts the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ToolResultStatus {
    Success,
    Error,
}

/// The reasoning of an earlier assistant turn, as it must be resent.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReasoningContent {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_text: Option<ReasoningText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redacted_content: Option<String>,
}

/// The visible reasoning and the signature that covers it, together.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ReasoningText {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}
