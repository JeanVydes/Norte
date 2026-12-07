//! The typed request body of the `Messages` wire.
//!
//! Every field the adapter writes is a struct or enum here, serialized with
//! `serde`, instead of a `serde_json::json!` literal: a misspelled key or a
//! wrong value shape is a compile error rather than a request the vendor
//! rejects at runtime.
//!
//! `serde_json::Value` stays where the data is not ours: a tool's argument
//! schema, the arguments a model produced, a JSON schema the caller supplied,
//! and the verbatim vendor payloads the extension splice and continuity replay
//! carry. Those travel as [`Block::Vendor`], the one documented remainder
//! variant of an open-ended block list.

use norte_core::ToolChoice;
use serde::Serialize;
use serde_json::Value;

/// The body of one `POST /v1/messages`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct MessagesBody {
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub system: Vec<Block>,
    pub messages: Vec<WireMessage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoiceBody>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stop_sequences: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Thinking>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_config: Option<OutputConfig>,
}

/// One turn of the conversation.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct WireMessage {
    pub role: WireRole,
    pub content: Vec<Block>,
}

/// The two roles the wire accepts.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WireRole {
    User,
    Assistant,
}

/// One content block.
///
/// The struct variants are the blocks this adapter writes; [`Block::Vendor`]
/// is the documented remainder for everything the vendor itself produced and
/// that is replayed verbatim: a thinking block, an extension, a tool
/// declaration.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Block {
    Text(TextBlock),
    ToolUse(ToolUseBlock),
    ToolResult(ToolResultBlock),
    Image(ImageBlock),
    Document(DocumentBlock),
    /// A block this adapter does not model, replayed as the vendor sent it.
    Vendor(Value),
}

/// A text block.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TextBlock {
    #[serde(rename = "type")]
    pub kind: TextKind,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
}

/// The only text block the API has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TextKind {
    Text,
}

/// A call the model made.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ToolUseBlock {
    #[serde(rename = "type")]
    pub kind: ToolUseKind,
    pub id: String,
    pub name: String,
    pub input: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
}

/// The only tool-use block the API has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolUseKind {
    ToolUse,
}

/// The result of a call, back to the model.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ToolResultBlock {
    #[serde(rename = "type")]
    pub kind: ToolResultKind,
    pub tool_use_id: String,
    pub content: ToolResultContent,
    pub is_error: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
}

/// The only tool-result block the API has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolResultKind {
    ToolResult,
}

/// What a tool result carries: one string, or blocks when it holds media.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum ToolResultContent {
    Text(String),
    Blocks(Vec<Block>),
}

/// An image, with the source it came from.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ImageBlock {
    #[serde(rename = "type")]
    pub kind: ImageKind,
    pub source: MediaSourceBlock,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
}

/// The only image block the API has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ImageKind {
    Image,
}

/// A document, with the source it came from.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct DocumentBlock {
    #[serde(rename = "type")]
    pub kind: DocumentKind,
    pub source: MediaSourceBlock,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
}

/// The only document block the API has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DocumentKind {
    Document,
}

/// Where a media block's bytes live.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum MediaSourceBlock {
    /// Inline bytes, base64 encoded.
    Base64 { media_type: String, data: String },
    /// A URL the vendor fetches.
    Url { url: String },
    /// A file the vendor already holds.
    File { file_id: String },
}

/// A cache breakpoint.
#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct CacheControl {
    #[serde(rename = "type")]
    pub kind: CacheControlKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl: Option<&'static str>,
}

/// The only breakpoint kind the API has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CacheControlKind {
    Ephemeral,
}

/// The `thinking` object: which of the two thinking APIs the request selects.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Thinking {
    /// Thinking is off.
    Disabled,
    /// Manual extended thinking, with its token budget.
    Enabled {
        budget_tokens: u32,
        display: ThinkingDisplay,
    },
    /// Adaptive thinking, whose depth is the effort level.
    Adaptive { display: ThinkingDisplay },
}

/// Whether the model's thinking is shown to the caller.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThinkingDisplay {
    Summarized,
}

/// The `tool_choice` of a request: a tagged object, not a string, and the only
/// wire of the four with `disable_parallel_tool_use`.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ToolChoiceBody {
    Auto {
        #[serde(skip_serializing_if = "Option::is_none")]
        disable_parallel_tool_use: Option<bool>,
    },
    None {
        #[serde(skip_serializing_if = "Option::is_none")]
        disable_parallel_tool_use: Option<bool>,
    },
    Any {
        #[serde(skip_serializing_if = "Option::is_none")]
        disable_parallel_tool_use: Option<bool>,
    },
    Tool {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        disable_parallel_tool_use: Option<bool>,
    },
}

impl ToolChoiceBody {
    /// The choice for `choice`, with `disable_parallel_tool_use` set when the
    /// request asked for it.
    pub(crate) fn new(
        choice: &ToolChoice,
        name: Option<String>,
        disable_parallel: bool,
    ) -> Option<Self> {
        let parallel = disable_parallel.then_some(true);
        match choice {
            ToolChoice::Auto => Some(Self::Auto {
                disable_parallel_tool_use: parallel,
            }),
            ToolChoice::None => Some(Self::None {
                disable_parallel_tool_use: parallel,
            }),
            ToolChoice::Required => Some(Self::Any {
                disable_parallel_tool_use: parallel,
            }),
            ToolChoice::Tool(_) => Some(Self::Tool {
                name: name?,
                disable_parallel_tool_use: parallel,
            }),
            // A variant a future core adds: the vendor's default is the only
            // honest answer, not a guess at what it meant.
            _ => None,
        }
    }
}

/// A tool declaration, verbatim: a function's schema or the vendor's own.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Tool {
    Function(FunctionTool),
    Vendor(Value),
}

/// A function the model may call.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct OutputConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<OutputFormat>,
}

/// The structured-output request.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct OutputFormat {
    #[serde(rename = "type")]
    pub kind: OutputFormatKind,
    pub schema: Value,
}

/// The structured-output spelling this wire has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OutputFormatKind {
    JsonSchema,
}
