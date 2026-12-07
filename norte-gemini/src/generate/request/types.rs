//! The typed request body of the `generateContent` wire.
//!
//! Every field the adapter writes is a struct or enum here, serialized with
//! `serde`, instead of a `serde_json::json!` literal: a misspelled key or a
//! wrong value shape is a compile error rather than a request the vendor
//! rejects at runtime.
//!
//! `serde_json::Value` stays where the data is not ours: a JSON Schema
//! document the caller supplied, the arguments a model produced, and the
//! verbatim vendor parts that continuity replay carries. Those travel as
//! [`WirePart::Vendor`], the one documented remainder variant of an open-ended
//! part list.

use serde::Serialize;
use serde_json::Value;

/// The body of one `POST models/{model}:generateContent`.
///
/// `model` and `ttl` are only written for a cached-content request, which names
/// the resource it creates; every other call leaves them out.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GenerateBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_instruction: Option<SystemInstruction>,
    pub contents: Vec<Content>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_config: Option<ToolConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generation_config: Option<GenerationConfig>,
}

/// The system prompt, as a content with no role.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SystemInstruction {
    pub parts: Vec<WirePart>,
}

/// One turn of the conversation.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Content {
    pub role: ContentRole,
    pub parts: Vec<WirePart>,
}

/// The two roles `contents` knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ContentRole {
    User,
    Model,
}

/// One part of a turn.
///
/// The struct variants are the parts this adapter writes; [`WirePart::Vendor`] is
/// the documented remainder for everything the vendor itself produced and that
/// is replayed verbatim.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum WirePart {
    Text(TextPart),
    FunctionCall(FunctionCallPart),
    FunctionResponse(FunctionResponsePart),
    InlineData(InlineData),
    FileData(FileData),
    /// A part this adapter does not model, replayed as the vendor sent it.
    Vendor(Value),
}

/// Plain text.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TextPart {
    pub text: String,
}

/// A call the model made.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FunctionCallPart {
    pub function_call: FunctionCall,
}

/// The call itself: the name and the arguments the model produced.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionCall {
    pub name: String,
    pub args: Value,
}

/// The result of a call, back to the model.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FunctionResponsePart {
    pub function_response: FunctionResponse,
}

/// The result itself, with any media the call returned.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionResponse {
    pub name: String,
    pub response: FunctionResponsePayload,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<WirePart>,
}

/// What the call returned, under the field the model reads.
///
/// The value is the caller's: the text the host rendered, or the structured
/// data when there was no text at all.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionResponsePayload {
    pub result: Value,
}

/// Bytes sent inline.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InlineData {
    pub inline_data: Blob,
}

/// A blob's MIME type and its base64 bytes.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Blob {
    pub mime_type: String,
    pub data: String,
}

/// A resource the vendor fetches by URI.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileData {
    pub file_data: FileReference,
}

/// The MIME type and URI of a file.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileReference {
    pub mime_type: String,
    pub file_uri: String,
}

/// One entry of `tools`.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Tool {
    Functions(FunctionDeclarations),
    /// A provider tool, replayed as the vendor declared it.
    Vendor(Value),
}

/// The host-executed functions the model may call.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FunctionDeclarations {
    pub function_declarations: Vec<FunctionDeclaration>,
}

/// One function's declaration.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionDeclaration {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// How the model may call tools.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolConfig {
    pub function_calling_config: FunctionCallingConfig,
}

/// The calling mode, with the names it allows.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FunctionCallingConfig {
    pub mode: FunctionCallingMode,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allowed_function_names: Vec<String>,
}

/// The three calling modes the API has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum FunctionCallingMode {
    Auto,
    None,
    Any,
}

/// The sampling and output settings of one request.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GenerationConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stop_sequences: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_mime_type: Option<ResponseMimeType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_schema: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_config: Option<ThinkingConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_logprobs: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logprobs: Option<u32>,
}

/// The only MIME type a structured answer uses.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResponseMimeType {
    #[serde(rename = "application/json")]
    Json,
}

/// How deep the model thinks.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThinkingConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_thoughts: Option<bool>,
}

/// The thinking levels the API knows.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum ThinkingLevel {
    Minimal,
    Low,
    Medium,
    High,
}
