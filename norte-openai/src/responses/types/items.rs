//! The items of the `Responses` wire's `input` array: one turn of the
//! conversation, its blocks, and the cache breakpoint a boundary places.
//!
//! A message item carries content blocks; a tool call and its output are items
//! of their own, and vendor material replays as the item it was. The enum is
//! open-ended by design: the vendor's own object is the documented remainder.

use norte_core::Role;
use serde::Serialize;
use serde_json::Value;

use super::CacheBreakpoint;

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
    Vendor(serde_json::Map<String, Value>),
}

/// A `message` input item.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct MessageItem {
    #[serde(rename = "type")]
    pub kind: MessageKind,
    pub role: RoleName,
    pub content: Vec<MessageBlock>,
}

/// The `role` of a message item, from the neutral [`Role`].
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
#[allow(
    clippy::enum_variant_names,
    reason = "each variant is an input block, and the shared suffix says so"
)]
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
