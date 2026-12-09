//! The content-block lifecycle: start, delta and stop.

use norte_core::{Error, ExtensionPart, Part, ReasoningVisibility, Result, StreamEvent};
use serde_json::Value;

use norte_core::wire::{opt_str, str_field, u32_field};

use super::decoder::Decoder;
use super::reasoning::ReasoningState;
use crate::messages::citation::citation_of;

impl Decoder {
    pub(super) fn block_start(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field("anthropic", value, "index")?;
        let block = value
            .get("content_block")
            .ok_or_else(|| Error::Codec("anthropic wire: missing content_block".to_owned()))?;
        match opt_str(block, "type") {
            Some("text") => {
                let mut events = vec![StreamEvent::TextStart { index }];
                if let Some(citations) = block.get("citations").and_then(Value::as_array) {
                    for item in citations {
                        events.push(StreamEvent::Citation {
                            index,
                            citation: citation_of(item)?,
                        });
                    }
                }
                Ok(events)
            }
            Some("thinking") => {
                let state = ReasoningState {
                    text: opt_str(block, "thinking").unwrap_or_default().to_owned(),
                    signature: opt_str(block, "signature").unwrap_or_default().to_owned(),
                    redacted: false,
                };
                self.reasoning.insert(index, state);
                Ok(vec![StreamEvent::ReasoningStart {
                    index,
                    visibility: ReasoningVisibility::Full,
                }])
            }
            Some("redacted_thinking") => {
                let state = ReasoningState {
                    text: String::new(),
                    signature: opt_str(block, "data").unwrap_or_default().to_owned(),
                    redacted: true,
                };
                self.reasoning.insert(index, state);
                Ok(vec![StreamEvent::ReasoningStart {
                    index,
                    visibility: ReasoningVisibility::Redacted,
                }])
            }
            Some("tool_use") => self.tool_use(index, block),
            _ => {
                self.opaque.insert(index, (block.clone(), String::new()));
                Ok(Vec::new())
            }
        }
    }

    pub(super) fn block_delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field("anthropic", value, "index")?;
        let delta = value
            .get("delta")
            .ok_or_else(|| Error::Codec("anthropic wire: missing delta".to_owned()))?;
        match opt_str(delta, "type") {
            Some("text_delta") => Ok(vec![StreamEvent::TextDelta {
                index,
                text: str_field("anthropic", delta, "text")?.to_owned(),
            }]),
            Some("input_json_delta") => {
                let partial = str_field("anthropic", delta, "partial_json")?.to_owned();
                if let Some(call_id) = self.calls.get(&index).copied() {
                    Ok(vec![StreamEvent::ToolCallDelta {
                        index,
                        call_id,
                        name: None,
                        arguments: partial,
                    }])
                } else if let Some((_, buffer)) = self.opaque.get_mut(&index) {
                    buffer.push_str(&partial);
                    Ok(Vec::new())
                } else {
                    Ok(Vec::new())
                }
            }
            Some("citations_delta") => {
                let citation = delta.get("citation").ok_or_else(|| {
                    Error::Codec("anthropic wire: citations_delta has no citation".to_owned())
                })?;
                Ok(vec![StreamEvent::Citation {
                    index,
                    citation: citation_of(citation)?,
                }])
            }
            Some("thinking_delta" | "signature_delta") => self.reasoning_delta(index, delta),
            _ => Ok(Vec::new()),
        }
    }

    pub(super) fn block_stop(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field("anthropic", value, "index")?;
        if let Some(event) = self.reasoning_stop(index)? {
            return Ok(vec![event]);
        }
        if let Some((mut block, buffer)) = self.opaque.remove(&index) {
            if !buffer.is_empty() {
                if let Ok(input) = serde_json::from_str::<Value>(&buffer) {
                    if let Value::Object(fields) = &mut block {
                        fields.insert("input".to_owned(), input);
                    }
                }
            }
            if let Some(event) = self.vendor_tools.event(index, &block)? {
                return Ok(vec![
                    StreamEvent::Continuity {
                        index,
                        fragment: self.continuity.fragment(&block)?,
                    },
                    event,
                ]);
            }
            return Ok(vec![StreamEvent::Part {
                index,
                part: Part::Extension(ExtensionPart {
                    namespace: "anthropic".to_owned(),
                    data: block,
                }),
            }]);
        }
        if self.calls.remove(&index).is_some() {
            return Ok(vec![StreamEvent::ToolCallDone { index }]);
        }
        Ok(Vec::new())
    }
}
