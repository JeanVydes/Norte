//! Decode a completed Messages response, independently of its delivery envelope.
use norte_core::{
    CallId, Citation, ContinuityAdapter, Error, ExtensionPart, FinishReason, GenerationId, Message,
    MessageOrigin, MessageStatus, Model, ModelId, ModelRef, Part, ProviderToolCallPart,
    ProviderToolResultPart, ReasoningPart, ReasoningVisibility, Result, Role, StreamEvent,
    TextPart, ToolCallPart,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::{
    AnthropicMessages,
    block::{CallBinding, TextKind, ThinkingBlock, ToolUseBlock},
    citation::citations,
    finish_reason,
    provider::ProviderTools,
    usage::{NativeUsage, usage_aliases},
};
use crate::continuity::AnthropicContinuity;

/// A normalized assistant message with response metadata specific to this wire.
#[derive(Debug)]
pub struct MessageOutput {
    /// The core message and its model-bound replay state and token accounting.
    pub message: Message,
    /// Message identifier returned by the provider, not a local generation identifier.
    pub id: String,
    /// Native reason, including distinctions such as end of turn versus matched sequence.
    pub stop_reason: String,
    /// The sequence matched if this message finished at a stop sequence.
    pub stop_sequence: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct NativeMessage {
    id: String,
    model: ModelId,
    role: Role,
    #[serde(rename = "type")]
    _kind: MessageKind,
    content: Vec<OutputBlock>,
    stop_reason: String,
    stop_sequence: Option<String>,
    usage: NativeUsage,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum MessageKind {
    Message,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OutputBlock {
    Text {
        #[serde(rename = "type")]
        _kind: TextKind,
        text: String,
        #[serde(default, deserialize_with = "citations")]
        citations: Vec<Citation>,
    },
    Tool(ToolUseBlock),
    Thinking(ThinkingBlock),
    Extension(VendorBlock),
}
#[derive(Deserialize, serde::Serialize)]
struct VendorBlock {
    #[serde(rename = "type", deserialize_with = "extension_kind")]
    kind: String,
    // Vendor-owned payload for a block outside the ordinary text, reasoning and tool schema.
    #[serde(flatten)]
    fields: Map<String, Value>,
}
fn extension_kind<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    let kind = String::deserialize(d)?;
    if matches!(
        kind.as_str(),
        "" | "text" | "tool_use" | "thinking" | "redacted_thinking"
    ) {
        return Err(serde::de::Error::custom("malformed known Messages block"));
    }
    Ok(kind)
}
impl NativeMessage {
    pub(crate) fn normalize(self, adapter: &AnthropicMessages) -> Result<MessageOutput> {
        if self.role != Role::Assistant || self.id.is_empty() || self.stop_reason.is_empty() {
            return Err(Error::Codec(
                "invalid completed Messages response header".into(),
            ));
        }
        let reason = finish_reason(&self.stop_reason);
        let status = if reason == FinishReason::Length {
            MessageStatus::Truncated
        } else {
            MessageStatus::Complete
        };
        let usage = self
            .usage
            .normalize(usage_aliases(adapter.profile().quirks()));
        if usage.input_tokens.is_none() || usage.output_tokens.is_none() {
            return Err(Error::Codec(
                "completed Messages response has no input/output counters".into(),
            ));
        }
        // Retrieval authenticates the account, not the model that generated each row.
        let model = ModelRef::new(adapter.reference().provider.clone(), self.model);
        let continuity =
            AnthropicContinuity::new(adapter.continuity.family().clone(), model.clone());
        let origin = MessageOrigin::new(model, GenerationId::new(), reason, usage, status);
        let mut tools = ProviderTools::default();
        let parts = self
            .content
            .into_iter()
            .map(|b| b.normalize(&continuity, &mut tools))
            .collect::<Result<_>>()?;
        Ok(MessageOutput {
            message: Message::new(self.role, parts).with_origin(origin),
            id: self.id,
            stop_reason: self.stop_reason,
            stop_sequence: self.stop_sequence,
        })
    }
}
impl OutputBlock {
    fn normalize(
        self,
        continuity: &AnthropicContinuity,
        tools: &mut ProviderTools,
    ) -> Result<Part> {
        match self {
            Self::Text {
                text, citations, ..
            } => Ok(Part::Text(TextPart {
                text,
                citations,
                continuity: None,
            })),
            Self::Tool(tool) => Ok(Part::ToolCall(ToolCallPart {
                call_id: CallId::new(),
                name: tool.name.parse()?,
                arguments: tool.input,
                continuity: Some(continuity.merge(
                    None,
                    continuity.fragment(&CallBinding {
                        tool_use_id: &tool.id,
                    })?,
                )?),
            })),
            Self::Thinking(block) => {
                let token = continuity.merge(None, continuity.fragment(&block)?)?;
                let (visibility, text) = match block {
                    ThinkingBlock::Thinking { thinking, .. } => {
                        (ReasoningVisibility::Full, thinking)
                    }
                    ThinkingBlock::RedactedThinking { .. } => {
                        (ReasoningVisibility::Redacted, String::new())
                    }
                };
                Ok(Part::Reasoning(ReasoningPart {
                    visibility,
                    text,
                    continuity: Some(token),
                }))
            }
            Self::Extension(block) => {
                let native = serde_json::to_value(block)?;
                match tools.event(0, &native)? {
                    Some(StreamEvent::ProviderToolCall {
                        call_id,
                        tool,
                        input,
                        ..
                    }) => Ok(Part::ProviderToolCall(ProviderToolCallPart {
                        call_id,
                        tool,
                        input,
                        continuity: Some(continuity.build(&native)?),
                    })),
                    Some(StreamEvent::ProviderToolResult {
                        call_id,
                        tool,
                        output,
                        citations,
                        ..
                    }) => Ok(Part::ProviderToolResult(ProviderToolResultPart {
                        call_id,
                        tool,
                        output,
                        citations,
                        continuity: Some(continuity.build(&native)?),
                    })),
                    _ => Ok(Part::Extension(ExtensionPart {
                        namespace: "anthropic".into(),
                        data: native,
                    })),
                }
            }
        }
    }
}
