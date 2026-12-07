//! The typed request body of the `Responses` wire.
//!
//! Every field the adapter writes is a struct or enum here, serialized with
//! `serde`, instead of a `serde_json::json!` literal. The reasons are the ones a
//! typed model exists for: a misspelled key or a wrong value shape is a compile
//! error rather than a request the vendor rejects at runtime, a field's meaning
//! is documented where it is declared, and the body can be read as what it is.
//!
//! Two things stay `serde_json::Value` on purpose:
//!
//! - the host's own payloads, which this crate does not own: a tool's argument
//!   schema, a structured output schema, the arguments a model produced for a call,
//!   and the verbatim `Extension` part a vendor block round-trips as;
//! - the extension splice, which is by definition open-ended.
//!
//! Every struct skips a field that is absent, so the body carries only what the
//! request asked for.
//!
//! The vocabulary itself is never reinvented: a role is
//! [`norte_core::Role`], an effort is [`norte_core::ReasoningEffort`], and a
//! type here only says how this wire spells them. A neutral enum that already
//! exists is reused, and one is added to the core only when it is genuinely
//! shared.

use norte_core::{ReasoningEffort, Role};
use serde::{Serialize, Serializer};
use serde_json::Value;

/// The body of one `POST /responses`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ResponsesBody {
    pub model: String,
    pub input: Vec<InputItem>,
    pub stream: bool,
    pub store: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<Reasoning>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<Include>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<TextConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_logprobs: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_cache_key: Option<String>,
}

/// The `tool_choice` field: three bare strings or a forced function.
///
/// Untagged, because the wire has no tag of its own: the three modes are a
/// bare string and a forced tool is an object, so the shape is the variant.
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
    pub name: String,
}

/// The `type` of a forced function, always `function`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FunctionKind {
    Function,
}

/// The `reasoning` object: the effort and how its summary is returned.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Reasoning {
    pub effort: Effort,
    pub summary: Summary,
}

/// The reasoning effort, as this wire spells it.
///
/// It is the neutral [`ReasoningEffort`] and not a copy of it: the only value
/// this wire has that the neutral enum does not is `none`, for a request that
/// turned reasoning off (off is a mode, not a level), so that is the only extra
/// variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Effort {
    /// Reasoning is off.
    None,
    /// One of the neutral effort levels.
    Level(ReasoningEffort),
}

impl Serialize for Effort {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::None => serializer.serialize_str("none"),
            // The neutral enum already spells its own levels for the wire
            // (`snake_case`, with `xhigh` as the vendor writes it).
            Self::Level(effort) => effort.serialize(serializer),
        }
    }
}

/// How much of the reasoning the provider returns.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Summary {
    Auto,
}

/// One entry of the `include` array: what the response should carry beyond its
/// parts.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Include {
    #[serde(rename = "reasoning.encrypted_content")]
    ReasoningEncryptedContent,
    #[serde(rename = "message.output_text.logprobs")]
    MessageOutputTextLogprobs,
}

/// The `text` object: how the output is formatted.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TextConfig {
    pub format: TextFormat,
}

/// The output format: a named, strict JSON schema.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TextFormat {
    #[serde(rename = "type")]
    pub kind: FormatKind,
    pub name: String,
    pub schema: Value,
    pub strict: bool,
}

/// The `type` of a JSON-schema format, always `json_schema`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FormatKind {
    JsonSchema,
}

/// One item of the `input` array.
///
/// The four shapes the adapter writes are typed; the last variant is the
/// remainder the wire itself defines, a vendor item re-emitted verbatim (a
/// replayed reasoning or provider-tool item from a continuity token, or an
/// `Extension` part), which no type here can describe because it is the
/// vendor's own object.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum InputItem {
    Message(MessageItem),
    FunctionCall(FunctionCallItem),
    FunctionCallOutput(FunctionCallOutputItem),
    Vendor(Value),
}

/// A `message` input item.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct MessageItem {
    #[serde(rename = "type")]
    pub kind: MessageKind,
    pub role: RoleName,
    pub content: Vec<MessageBlock>,
}

/// The `role` of a message item, from the neutral [`Role`](norte_core::Role).
///
/// The neutral vocabulary is mapping-neutral; each wire spells it its own way.
/// This one has `system`, `developer`, `user` and `assistant` as message roles
/// and never `tool` (a tool answer is its own item type, `function_call_output`),
/// so a tool message maps to `user`, which is what its content is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RoleName {
    System,
    Developer,
    User,
    Assistant,
}

impl From<Role> for RoleName {
    fn from(role: Role) -> Self {
        match role {
            Role::System => Self::System,
            Role::Developer => Self::Developer,
            Role::Assistant => Self::Assistant,
            // `User` is what is left, and `Tool` too: a tool answer is its own
            // item type here, so its content travels as a user message. A role
            // a future core adds has no better home than the user turn.
            _ => Self::User,
        }
    }
}

/// The `type` of a message item, always `message`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MessageKind {
    Message,
}

/// A `function_call` input item.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionCallItem {
    #[serde(rename = "type")]
    pub kind: FunctionCallKind,
    pub call_id: String,
    pub name: String,
    pub arguments: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// The `type` of a function-call item, always `function_call`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FunctionCallKind {
    FunctionCall,
}

/// A `function_call_output` input item.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct FunctionCallOutputItem {
    #[serde(rename = "type")]
    pub kind: FunctionCallOutputKind,
    pub call_id: String,
    pub output: Value,
}

/// The `type` of a function-call-output item, always `function_call_output`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FunctionCallOutputKind {
    FunctionCallOutput,
}

/// One content block of an input message.
///
/// The variants are named as the wire names them (`input_text`,
/// `input_image`, `input_file`): the prefix is the vendor's, not a habit.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(clippy::enum_variant_names)]
pub(crate) enum InputBlock {
    InputText {
        text: String,
    },
    InputImage {
        #[serde(skip_serializing_if = "Option::is_none")]
        image_url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        file_id: Option<String>,
    },
    InputFile {
        filename: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        file_data: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        file_url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        file_id: Option<String>,
    },
}

/// One content block of an assistant message.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum OutputBlock {
    OutputText { text: String },
    Refusal { refusal: String },
}

/// A content block, as an item's `content` array holds it: a block of an input
/// message or of an assistant one.
///
/// The two sets are disjoint (`input_text`/`input_image`/`input_file` against
/// `output_text`/`refusal`), so one enum names both instead of a `Value`.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum ContentBlock {
    Input(InputBlock),
    Output(OutputBlock),
}

/// A `message` item's content, which may also carry a cache breakpoint.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct MessageBlock {
    #[serde(flatten)]
    pub block: ContentBlock,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_cache_breakpoint: Option<CacheBreakpoint>,
}

/// The `prompt_cache_breakpoint` a cache boundary places on a content block.
#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct CacheBreakpoint {
    pub mode: CacheMode,
}

/// How the breakpoint is chosen, always `explicit`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CacheMode {
    Explicit,
}
