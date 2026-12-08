//! The `messages` array of the `Chat Completions` wire: one turn, its content,
//! and the blocks a multimodal turn sends.
//!
//! Each struct skips a field that is absent, so a message carries only what the
//! turn asked for, and the untagged enums let one field be a plain string or a
//! list of blocks without a wrapper object.

use serde::Serialize;
use serde_json::Value;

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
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
    /// The vendor's own material, replayed under the key it came in.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub extra: Option<(String, Value)>,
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
    /// A `JSON` string by default, or the object itself on a wire that takes
    /// one.
    pub arguments: Value,
}
