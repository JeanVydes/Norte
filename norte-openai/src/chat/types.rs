//! The typed request body of the `Chat Completions` wire.
//!
//! Every field the adapter writes is a struct or enum here, serialized with
//! `serde`, instead of a `serde_json::json!` literal: a misspelled key or a
//! wrong value shape is a compile error rather than a request the vendor
//! rejects at runtime.
//!
//! `serde_json::Value` stays where the data is not ours: a tool's argument
//! schema, the arguments a model produced, a `logit_bias` map, and the
//! verbatim vendor payloads the extension splice and continuity replay carry.
//!
//! Every struct skips a field that is absent, so the body carries only what the
//! request asked for.
//!
//! The vocabulary is never reinvented: a tool choice is
//! [`norte_core::ToolChoice`] and an effort is [`norte_core::ReasoningEffort`];
//! a type here only says how this wire spells them.

use norte_core::ReasoningEffort;
use serde::Serialize;
use serde_json::Value;

/// The body of one `POST /chat/completions`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ChatBody {
    pub model: String,
    pub messages: Vec<Message>,
    pub stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_options: Option<StreamOptions>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<Effort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_a: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repetition_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logit_bias: Option<std::collections::BTreeMap<String, f32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logprobs: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_logprobs: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stop: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_cache_key: Option<String>,
}

/// The `stream_options` object.
#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct StreamOptions {
    pub include_usage: bool,
}

/// The `tool_choice` field: three bare strings or a forced function.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum ToolChoice {
    Mode(Mode),
    Function(ForcedFunction),
}

/// The three modes, as bare strings.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    Auto,
    None,
    Required,
}

/// A forced function tool.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ForcedFunction {
    #[serde(rename = "type")]
    pub kind: FunctionKind,
    pub function: FunctionName,
}

/// The `type` of a forced function, always `function`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FunctionKind {
    Function,
}

/// The name of the forced function.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionName {
    pub name: String,
}

/// The reasoning effort as this wire spells it.
///
/// It is the neutral [`ReasoningEffort`] plus `none`, which the wire has for a
/// request that turned reasoning off: off is a mode, not a level, so the
/// neutral enum does not carry it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effort {
    None,
    Level(ReasoningEffort),
}

impl Serialize for Effort {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::None => serializer.serialize_str("none"),
            Self::Level(effort) => effort.serialize(serializer),
        }
    }
}

/// The `response_format` object: a strict, named JSON schema.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ResponseFormat {
    #[serde(rename = "type")]
    pub kind: ResponseFormatKind,
    pub json_schema: JsonSchema,
}

/// The `type` of a response format, always `json_schema`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResponseFormatKind {
    JsonSchema,
}

/// The schema a structured response must satisfy.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct JsonSchema {
    pub name: String,
    pub schema: Value,
    pub strict: bool,
}

/// One entry of the `messages` array.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Message {
    Chat(ChatMessage),
}

/// A message with a role and content.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ChatMessage {
    pub role: RoleName,
    pub content: Content,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<AudioReference>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCallItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

/// The `role` of a message, from the neutral [`Role`](norte_core::Role).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RoleName {
    System,
    User,
    Assistant,
    Tool,
}

/// The `content` of a message: plain text, or the blocks a multimodal turn
/// sends.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Content {
    Text(String),
    Blocks(Vec<ContentBlock>),
    /// The `null` an assistant message with tool calls and no text carries.
    None,
}

/// One content block of a user message.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ContentBlock {
    Text { text: String },
    ImageUrl { image_url: ImageUrl },
    InputAudio { input_audio: InputAudio },
    File { file: FileData },
}

/// The `image_url` object.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ImageUrl {
    pub url: String,
}

/// The `input_audio` object.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct InputAudio {
    pub data: String,
    pub format: AudioFormat,
}

/// The audio formats this wire accepts.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AudioFormat {
    Wav,
    Mp3,
}

/// The `file` object of a document block.
///
/// The field names are the wire's (`file_data`, `file_id`), so the struct's own
/// name repeats in them by design.
#[allow(clippy::struct_field_names)]
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FileData {
    pub filename: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
}

/// The vendor id of a previous audio response, replayed by reference.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct AudioReference {
    pub id: String,
}

/// One entry of an assistant message's `tool_calls`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ToolCallItem {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: ToolCallKind,
    pub function: CalledFunction,
}

/// The `type` of a tool call, always `function`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolCallKind {
    Function,
}

/// The function an assistant message asked to run.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct CalledFunction {
    pub name: String,
    pub arguments: String,
}

/// One entry of the `tools` array: a function the model may call.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Tool {
    #[serde(rename = "type")]
    pub kind: ToolKind,
    pub function: FunctionDefinition,
}

/// The `type` of a tool, always `function` on this wire.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolKind {
    Function,
}

/// What a function tool is: its name, what it does and its argument schema.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub strict: bool,
}
