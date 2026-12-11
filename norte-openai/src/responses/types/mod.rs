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

use norte_core::ReasoningEffort;
use serde::{Serialize, Serializer};
use serde_json::Value;

mod items;

pub(crate) use items::{
    ContentBlock, FunctionCallItem, FunctionCallKind, FunctionCallOutputItem,
    FunctionCallOutputKind, InputBlock, InputItem, MessageBlock, MessageItem, MessageKind,
    OutputBlock, RoleName,
};

/// The body of one `POST /responses`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ResponsesBody<'a> {
    #[serde(flatten)]
    pub prompt: ResponsesPrompt<'a>,
    #[serde(flatten)]
    pub generation: GenerationOptions,
}

/// The inputs shared between Responses generation and native token counting.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ResponsesPrompt<'a> {
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<super::ResponsesContinuation<'a>>,
    pub model: String,
    pub input: Vec<InputItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel_tool_calls: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<Reasoning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<TextConfig>,
}

/// Controls not accepted by the input-token counting endpoint.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct GenerationOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    pub store: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<Include>,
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

/// Function parameters are ours to encode; a native provider-tool declaration
/// belongs to the host and is forwarded verbatim.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Tool {
    Function {
        #[serde(rename = "type")]
        kind: FunctionKind,
        #[serde(flatten)]
        definition: crate::function_definition::FunctionDefinition,
    },
    Vendor(serde_json::Map<String, Value>),
}

/// Even an opaque provider record must be an object inside native item/tool arrays.
pub(super) fn vendor_record(value: Value) -> norte_core::Result<serde_json::Map<String, Value>> {
    match value {
        Value::Object(record) => Ok(record),
        _ => Err(norte_core::Error::InvalidInput(
            "Responses vendor record must be an object".into(),
        )),
    }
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
