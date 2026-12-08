use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::continuity::ContinuityToken;
use crate::domain::media::MediaPart;
use crate::id::{CallId, ToolName};

pub use crate::domain::citation::{Citation, CitationSource};

mod access;

/// How much of a model's reasoning the provider made available.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ReasoningVisibility {
    /// The full reasoning text.
    Full,
    /// A provider-written summary of it.
    Summary,
    /// The model reasoned, but the provider returned the reasoning redacted.
    Redacted,
    /// The provider returned no reasoning for this part.
    Omitted,
}

/// A run of text in a message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPart {
    /// The text.
    pub text: String,
    /// References the provider attached to the text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub citations: Vec<Citation>,
    /// The opaque material the adapter needs to replay this text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuity: Option<ContinuityToken>,
}

impl TextPart {
    /// A text part with no citations and no continuity material.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            citations: Vec::new(),
            continuity: None,
        }
    }
}

/// Reasoning the model produced, at the visibility the provider allowed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningPart {
    /// How much of the reasoning the provider made available.
    pub visibility: ReasoningVisibility,
    /// The reasoning text.
    pub text: String,
    /// The opaque material the adapter needs to replay this reasoning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuity: Option<ContinuityToken>,
}

/// A call the model asked the host to make.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallPart {
    /// The call.
    pub call_id: CallId,
    /// The tool's name.
    pub name: ToolName,
    /// The arguments document the model produced.
    pub arguments: Value,
    /// The opaque material the adapter needs to replay this call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuity: Option<ContinuityToken>,
}

/// The result of a tool call, as the host produced it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResultPart {
    /// The call this is the result of.
    pub call_id: CallId,
    /// The result's content.
    pub parts: Vec<Part>,
    /// The result's structured value, where it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured: Option<Value>,
    /// Whether the tool reported an error.
    #[serde(default)]
    pub is_error: bool,
}

impl ToolResultPart {
    /// A result carrying one text part.
    #[must_use]
    pub fn text(call_id: CallId, text: impl Into<String>) -> Self {
        Self {
            call_id,
            parts: vec![Part::Text(TextPart::new(text))],
            structured: None,
            is_error: false,
        }
    }

    /// An error result carrying one text part.
    #[must_use]
    pub fn error(call_id: CallId, text: impl Into<String>) -> Self {
        Self {
            is_error: true,
            ..Self::text(call_id, text)
        }
    }
}

/// Identity of a vendor-executed tool. The namespace keeps same-named tools
/// from different vendors or generations apart.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProviderTool {
    /// The vendor's namespace.
    pub namespace: String,
    /// The vendor's name for the tool.
    pub name: String,
}

/// A call to a tool the provider executed itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderToolCallPart {
    /// The call.
    pub call_id: CallId,
    /// The tool that ran.
    pub tool: ProviderTool,
    /// The input the vendor sent, kept verbatim.
    pub input: Value,
    /// The opaque material the adapter needs to replay this call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuity: Option<ContinuityToken>,
}

/// The result of a tool the provider executed itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderToolResultPart {
    /// The call this is the result of.
    pub call_id: CallId,
    /// The tool that ran.
    pub tool: ProviderTool,
    /// The output the vendor produced, kept verbatim.
    pub output: Value,
    /// References the provider attached to the result.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub citations: Vec<Citation>,
    /// The opaque material the adapter needs to replay this result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuity: Option<ContinuityToken>,
}

/// A refusal the model produced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusalPart {
    /// The refusal text.
    pub text: String,
}

/// Forward compatibility: an unknown wire block round-trips unchanged to the
/// vendor that produced it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionPart {
    /// The vendor's namespace.
    pub namespace: String,
    /// The block, kept verbatim.
    pub data: Value,
}

/// One element of a message's ordered content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
#[non_exhaustive]
pub enum Part {
    /// Text the model produced or the host supplied.
    Text(TextPart),
    /// Reasoning the model produced.
    Reasoning(ReasoningPart),
    /// Media bytes or a reference to them.
    Media(MediaPart),
    /// A call the model asked the host to make.
    ToolCall(ToolCallPart),
    /// The result of a host tool call.
    ToolResult(ToolResultPart),
    /// A call to a tool the provider executed itself.
    ProviderToolCall(ProviderToolCallPart),
    /// The result of a tool the provider executed itself.
    ProviderToolResult(ProviderToolResultPart),
    /// A refusal the model produced.
    Refusal(RefusalPart),
    /// A block the neutral model does not structure.
    Extension(ExtensionPart),
}
