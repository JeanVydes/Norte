//! The decoder's state, and how one frame moves it.

use std::collections::BTreeMap;

use norte_core::{CallId, ContinuitySemantics, Part, ReasoningVisibility, Result, StreamEvent};
use norte_http::Quirks;
use norte_http::eventstream::EventStreamMessage;
use serde_json::Value;

use crate::continuity::{BedrockContinuity, BedrockContinuityPayload};
use crate::converse::types::events::Event;
use crate::converse::types::response::{self, decode_error};

use super::metadata::{citation_of, finish_reason, usage_of};

/// The state of one open content block.
#[derive(Clone, Debug)]
pub(super) enum BlockState {
    /// A text block.
    Text,
    /// A reasoning block: visible, or redacted, with what it has so far.
    Reasoning {
        text: String,
        signature: String,
        redacted: String,
    },
    /// A tool call, by its vendor id.
    ToolCall { call_id: CallId, vendor_id: String },
    /// A block the neutral model does not structure, kept whole.
    Opaque(Value),
}

/// What the stream has said so far.
#[derive(Clone, Debug)]
pub(super) struct Decoder {
    continuity: BedrockContinuity,
    blocks: BTreeMap<u32, BlockState>,
    /// Why the model stopped, once `messageStop` arrived.
    stop_reason: Option<String>,
    /// Whether `messageStop` arrived: nothing new may follow it.
    stopped: bool,
    /// The usage payload, merged as it arrives.
    reported: Value,
    usage_aliases: Option<BTreeMap<String, String>>,
}

impl Decoder {
    pub(super) fn new(continuity: BedrockContinuity, quirks: &Quirks) -> Self {
        let usage_aliases = quirks.iter().find_map(|quirk| match quirk {
            norte_http::Quirk::UsageFieldAliases { fields } => Some(fields.clone()),
            _ => None,
        });
        Self {
            continuity,
            blocks: BTreeMap::new(),
            stop_reason: None,
            stopped: false,
            reported: Value::Object(serde_json::Map::new()),
            usage_aliases,
        }
    }

    pub(super) fn decode(&mut self, message: &EventStreamMessage) -> Result<Vec<StreamEvent>> {
        let event = response::event(message)?;
        if self.stopped && event.carries_content() {
            return Err(decode_error("content after the stream's messageStop"));
        }
        match event {
            Event::MessageStart => Ok(Vec::new()),
            Event::ContentBlockStart(start) => Ok(self.block_start(&start)),
            Event::ContentBlockDelta(delta) => self.block_delta(&delta),
            Event::ContentBlockStop(stop) => self.block_stop(stop.content_block_index),
            Event::MessageStop(stop) => self.message_stop(stop.stop_reason()),
            Event::Metadata(metadata) => Ok(self.metadata(&metadata)),
        }
    }

    /// The end of the model's answer: the finish is emitted here, and
    /// `metadata` may still follow it with usage and metrics, which the
    /// pipeline keeps after a finish.
    fn message_stop(&mut self, reason: &str) -> Result<Vec<StreamEvent>> {
        if self.stopped {
            return Err(decode_error("messageStop arrived twice"));
        }
        self.stopped = true;
        self.stop_reason = Some(reason.to_owned());
        Ok(vec![StreamEvent::Finish(finish_reason(Some(reason)))])
    }

    /// Usage and metrics, which follow the end of the message.
    ///
    /// The neutral vocabulary has no field for the provider's own measurements
    /// (its latency, say), and [`Usage::vendor`](norte_core::Usage::vendor) is
    /// exactly where a vendor's unmodelled extras survive: they are kept there
    /// verbatim, under their own key, rather than dropped or summed into a
    /// counter they are not.
    fn metadata(
        &mut self,
        metadata: &crate::converse::types::events::Metadata,
    ) -> Vec<StreamEvent> {
        let mut reported = false;
        if let Some(metrics) = metadata.metrics() {
            if let Some(object) = self.reported.as_object_mut() {
                object.insert("metrics".to_owned(), metrics.clone());
            }
            reported = true;
        }
        if let Some(usage) = metadata.usage() {
            crate::json::merge(&mut self.reported, usage);
            reported = true;
        }
        if reported {
            vec![StreamEvent::Usage(self.usage())]
        } else {
            Vec::new()
        }
    }

    fn block_start(
        &mut self,
        start: &crate::converse::types::events::ContentBlockStart,
    ) -> Vec<StreamEvent> {
        let index = start.content_block_index;
        let Some(tool) = start.start.tool_use.as_ref() else {
            self.blocks.insert(index, BlockState::Opaque(Value::Null));
            return Vec::new();
        };
        let call_id = CallId::new();
        self.blocks.insert(
            index,
            BlockState::ToolCall {
                call_id,
                vendor_id: tool.tool_use_id.clone(),
            },
        );
        vec![StreamEvent::ToolCallStart {
            index,
            call_id,
            name: tool.name.clone(),
        }]
    }

    fn block_delta(
        &mut self,
        delta: &crate::converse::types::events::ContentBlockDelta,
    ) -> Result<Vec<StreamEvent>> {
        let index = delta.content_block_index;
        let delta = &delta.delta;
        if let Some(text) = delta.text() {
            return Ok(self.text(index, text));
        }
        if let Some(fragment) = delta.tool_input() {
            return self.tool_input(index, fragment);
        }
        if let Some(reasoning) = delta.reasoning() {
            return self.reasoning(index, reasoning);
        }
        if let Some(citation) = delta.citation() {
            return Ok(vec![StreamEvent::Citation {
                index,
                citation: citation_of(citation),
            }]);
        }
        Ok(Vec::new())
    }

    fn text(&mut self, index: u32, text: &str) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if !matches!(self.blocks.get(&index), Some(BlockState::Text)) {
            self.blocks.insert(index, BlockState::Text);
            events.push(StreamEvent::TextStart { index });
        }
        events.push(StreamEvent::TextDelta {
            index,
            text: text.to_owned(),
        });
        events
    }

    fn tool_input(&mut self, index: u32, fragment: &str) -> Result<Vec<StreamEvent>> {
        let Some(BlockState::ToolCall { call_id, .. }) = self.blocks.get(&index) else {
            return Err(decode_error(&format!(
                "tool arguments for block {index} before its start"
            )));
        };
        Ok(vec![StreamEvent::ToolCallDelta {
            index,
            call_id: *call_id,
            name: None,
            arguments: fragment.to_owned(),
        }])
    }

    fn reasoning(
        &mut self,
        index: u32,
        delta: &crate::converse::types::events::ReasoningDelta,
    ) -> Result<Vec<StreamEvent>> {
        let mut events = Vec::new();
        if !matches!(self.blocks.get(&index), Some(BlockState::Reasoning { .. })) {
            self.blocks.insert(
                index,
                BlockState::Reasoning {
                    text: String::new(),
                    signature: String::new(),
                    redacted: String::new(),
                },
            );
            events.push(StreamEvent::ReasoningStart {
                index,
                visibility: if delta.redacted_content.is_some() {
                    ReasoningVisibility::Redacted
                } else {
                    ReasoningVisibility::Full
                },
            });
        }
        let Some(BlockState::Reasoning {
            text,
            signature,
            redacted,
        }) = self.blocks.get_mut(&index)
        else {
            return Err(decode_error(&format!(
                "reasoning delta for block {index}, which is not reasoning"
            )));
        };
        if let Some(fragment) = &delta.text {
            text.push_str(fragment);
            events.push(StreamEvent::ReasoningDelta {
                index,
                text: fragment.clone(),
            });
        }
        // The signature arrives after the text and belongs to the same block:
        // it is kept beside it, never made into a second part.
        if let Some(fragment) = &delta.signature {
            signature.push_str(fragment);
        }
        if let Some(fragment) = &delta.redacted_content {
            redacted.push_str(fragment);
        }
        Ok(events)
    }

    fn block_stop(&mut self, index: u32) -> Result<Vec<StreamEvent>> {
        let Some(state) = self.blocks.remove(&index) else {
            return Err(decode_error(&format!(
                "stop of block {index}, which never started"
            )));
        };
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
                    redacted: (!redacted.is_empty()).then_some(redacted),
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
            BlockState::Opaque(value) => Ok(if value.is_null() {
                Vec::new()
            } else {
                vec![StreamEvent::Part {
                    index,
                    part: Part::Extension(norte_core::ExtensionPart {
                        namespace: "bedrock".to_owned(),
                        data: value,
                    }),
                }]
            }),
        }
    }

    /// The usage the provider reported, reading the counters it models and
    /// keeping the rest under their own keys.
    fn usage(&self) -> norte_core::Usage {
        usage_of(&self.reported, self.usage_aliases.as_ref())
    }
}
