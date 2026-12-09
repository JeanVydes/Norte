//! Closing a block: what it leaves as events, and what it gives back.
//!
//! A block that closes is finished exactly once, and its index is remembered as
//! closed: a later delta for it is a broken stream, not a new block. What a
//! closed block emits depends on what it was: reasoning leaves its continuity
//! (the signed text with its signature, or the redacted bytes, re-encoded), a
//! tool call leaves its vendor id and is marked done, and a shape this crate
//! does not model is preserved as the vendor sent it.

use norte_core::{CallId, ContinuitySemantics, Part, Result, StreamEvent};
use serde_json::Value;

use super::{BlockState, Decoder};
use crate::continuity::BedrockContinuityPayload;
use crate::converse::types::response::decode_error;

impl Decoder {
    pub(super) fn block_stop(&mut self, index: u32) -> Result<Vec<StreamEvent>> {
        let Some(state) = self.blocks.remove(&index) else {
            return Err(decode_error(&format!(
                "stop of block {index}, which never started"
            )));
        };
        self.closed.insert(index);
        // What the block held is given back: a long answer closes many
        // blocks, and the budget is about what is open, not what was seen.
        self.budget.release(index);
        match state {
            BlockState::Text => Ok(Vec::new()),
            BlockState::Reasoning {
                text,
                signature,
                redacted,
            } => {
                let payload = BedrockContinuityPayload::Reasoning {
                    text: (!text.is_empty()).then_some(text),
                    signature: (!signature.is_empty()).then_some(signature),
                    redacted: (!redacted.is_empty())
                        .then(|| norte_core::wire::base64_encode(&redacted)),
                };
                Ok(vec![StreamEvent::Continuity {
                    index,
                    fragment: self
                        .continuity
                        .fragment(&payload, ContinuitySemantics::Replace)?,
                }])
            }
            BlockState::ToolCall { vendor_id, .. } => {
                let fragment = self.continuity.fragment(
                    &BedrockContinuityPayload::ToolUse { vendor_id },
                    ContinuitySemantics::Replace,
                )?;
                Ok(vec![
                    StreamEvent::Continuity { index, fragment },
                    StreamEvent::ToolCallDone { index },
                ])
            }
            BlockState::Provider(value) | BlockState::ToolResult(value) => {
                Ok(vec![StreamEvent::Part {
                    index,
                    part: Part::ProviderToolCall(norte_core::ProviderToolCallPart {
                        call_id: CallId::new(),
                        tool: norte_core::ProviderTool {
                            namespace: "bedrock".to_owned(),
                            name: Self::value_name(&value),
                        },
                        input: value,
                        continuity: None,
                    }),
                }])
            }
            BlockState::Image(value) => Ok(vec![StreamEvent::Part {
                index,
                part: Part::Extension(norte_core::ExtensionPart {
                    namespace: "bedrock".to_owned(),
                    data: value,
                }),
            }]),
        }
    }

    /// The vendor name of a provider block, from its own object when it has
    /// one.
    fn value_name(value: &Value) -> String {
        value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("tool")
            .to_owned()
    }
}
