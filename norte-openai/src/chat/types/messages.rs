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
    /// The reasoning of the turn, in the shape the wire reads it: a string for
    /// a text format, the vendor blocks for a structured one.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<Reasoning>,
}

/// Reasoning replayed on an assistant turn, as the wire it came from spells it.
///
/// The field name travels with the value because it is the vendor's: a wire
/// that keeps reasoning in `reasoning_content` and one that keeps it in
/// `reasoning_details` read different keys, and neither is the other's.
#[derive(Clone, Debug)]
pub(crate) enum Reasoning {
    /// One text field, under the name the wire gives it.
    Text {
        /// The field name.
        field: String,
        /// The reasoning, joined in order.
        text: String,
    },
    /// A list of vendor blocks, under the name the wire gives it.
    Blocks {
        /// The field name.
        field: String,
        /// The blocks, kept verbatim so their ids and signatures survive.
        blocks: Vec<Value>,
    },
}

impl Reasoning {
    /// The field this reasoning is written under.
    pub(crate) fn field(&self) -> &str {
        match self {
            Self::Text { field, .. } | Self::Blocks { field, .. } => field,
        }
    }

    /// The value written under it.
    pub(crate) fn value(&self) -> Value {
        match self {
            Self::Text { text, .. } => Value::String(text.clone()),
            Self::Blocks { blocks, .. } => Value::Array(blocks.clone()),
        }
    }
}

impl Serialize for Reasoning {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry(self.field(), &self.value())?;
        map.end()
    }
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
#[allow(
    clippy::struct_field_names,
    reason = "the names are the wire's own keys, so they mirror the vendor's JSON"
)]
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
