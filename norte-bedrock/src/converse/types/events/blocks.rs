//! The members of a content block's start and delta, as the wire documents
//! them today.
//!
//! `ContentBlockDelta` is a union of `text`, `toolUse`, `toolResult`,
//! `reasoningContent`, `citation` and `image`; `ContentBlockStart` is a union
//! of `toolUse` and the provider-executed tool members. A delta is exactly one
//! member: the type keeps every member optional because that is how the wire
//! sends them, and [`Delta::member`] is what the decoder reads, so a payload
//! with two members is refused instead of one of them silently winning.

use serde::Deserialize;
use serde_json::Value;

/// The start of one content block.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContentBlockStart {
    pub content_block_index: u32,
    pub start: BlockStart,
}

/// What a new block is, as its members say.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BlockStart {
    #[serde(default)]
    pub tool_use: Option<ToolUseStart>,
    /// A tool the provider ran itself, whose shape is the vendor's.
    #[serde(default)]
    pub tool_result: Option<Value>,
}

/// The vendor identity of a tool call that just started.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ToolUseStart {
    pub tool_use_id: String,
    pub name: String,
}

/// What arrived in one delta, as its members say.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Delta {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub tool_use: Option<ToolUseDelta>,
    #[serde(default)]
    pub tool_result: Option<Value>,
    #[serde(default)]
    pub reasoning_content: Option<ReasoningDelta>,
    #[serde(default)]
    pub citation: Option<Value>,
    #[serde(default)]
    pub image: Option<Value>,
}

/// A fragment of a tool call's arguments, still a string.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ToolUseDelta {
    pub input: String,
}

/// A fragment of reasoning: exactly one of its text, its signature or the
/// redacted bytes.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReasoningDelta {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    #[serde(default)]
    pub redacted_content: Option<String>,
}

/// The one member a delta carries, typed.
#[derive(Clone, Debug)]
pub(crate) enum Member<'a> {
    /// Visible text.
    Text(&'a str),
    /// A fragment of a tool call's arguments.
    ToolUse(&'a str),
    /// A tool result the provider streamed, in its own shape.
    ToolResult(&'a Value),
    /// Reasoning: text, a signature or redacted bytes.
    Reasoning(&'a ReasoningDelta),
    /// A citation of the block.
    Citation(&'a Value),
    /// An image the model produced, in its own shape.
    Image(&'a Value),
}

impl Delta {
    /// The one member this delta carries.
    ///
    /// # Errors
    ///
    /// Returns a decode error naming the members when the wire sent more than
    /// one, which its union forbids.
    pub(crate) fn member(&self) -> norte_core::Result<Option<Member<'_>>> {
        let members: Vec<&str> = [
            ("text", self.text.is_some()),
            ("toolUse", self.tool_use.is_some()),
            ("toolResult", self.tool_result.is_some()),
            ("reasoningContent", self.reasoning_content.is_some()),
            ("citation", self.citation.is_some()),
            ("image", self.image.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, present)| present.then_some(name))
        .collect();
        match members.as_slice() {
            [] => Ok(None),
            [one] => Ok(match *one {
                "text" => self.text.as_deref().map(Member::Text),
                "toolUse" => self
                    .tool_use
                    .as_ref()
                    .map(|tool| Member::ToolUse(tool.input.as_str())),
                "toolResult" => self.tool_result.as_ref().map(Member::ToolResult),
                "reasoningContent" => self.reasoning_content.as_ref().map(Member::Reasoning),
                "citation" => self.citation.as_ref().map(Member::Citation),
                _ => self.image.as_ref().map(Member::Image),
            }),
            many => Err(norte_core::Error::Codec(format!(
                "bedrock converse stream: one delta carried several members: {}",
                many.join(", ")
            ))),
        }
    }
}

impl ReasoningDelta {
    /// The one member this fragment carries, as its name.
    ///
    /// # Errors
    ///
    /// Returns a decode error when the wire sent more than one, which the
    /// union forbids.
    pub(crate) fn member(&self) -> norte_core::Result<Option<&'static str>> {
        let members: Vec<&'static str> = [
            ("text", self.text.is_some()),
            ("signature", self.signature.is_some()),
            ("redactedContent", self.redacted_content.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, present)| present.then_some(name))
        .collect();
        match members.as_slice() {
            [] => Ok(None),
            [one] => Ok(Some(one)),
            many => Err(norte_core::Error::Codec(format!(
                "bedrock converse stream: one reasoning delta carried several members: {}",
                many.join(", ")
            ))),
        }
    }
}
