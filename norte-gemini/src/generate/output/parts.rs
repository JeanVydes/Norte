//! Parts received from Generate, with optional continuity and media annotations.
use super::super::content::{Blob, FileReference, FunctionCall};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
/// One native output part, including replay and media annotations.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    /// Generated text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Whether text is a thought summary.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thought: Option<bool>,
    /// Provider-owned continuation signature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
    /// Host tool invocation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_call: Option<FunctionCall<Map<String, Value>>>,
    /// Inline media.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_data: Option<Blob>,
    /// Referenced media.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_data: Option<FileReference>,
    /// Provider-executed code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable_code: Option<ExecutableCode>,
    /// Result of provider execution.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_execution_result: Option<CodeResult>,
    /// Clip offsets and sampling options.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_metadata: Option<VideoMetadata>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Native code execution request.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutableCode {
    /// Language label.
    pub language: String,
    /// Program supplied by the provider.
    pub code: String,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Native outcome of code execution.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeResult {
    /// Provider status label.
    pub outcome: String,
    /// Captured output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
/// Native media clip metadata.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoMetadata {
    /// Start offset in protobuf duration form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_offset: Option<String>,
    /// End offset in protobuf duration form.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_offset: Option<String>,
    /// Sampling frame rate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<serde_json::Number>,
    /// Additional provider-defined fields, retained verbatim.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
