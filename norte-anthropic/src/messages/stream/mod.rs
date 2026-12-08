use std::collections::BTreeMap;

use norte_core::{
    CallId, Citation, CitationSource, Error, ExtensionPart, FinishReason, ModelStream, Part,
    ProviderError, ProviderErrorKind, ProviderTool, ReasoningVisibility, Result, StreamEvent,
    Usage, VendorUsage,
};
use norte_http::{SseStream, decode_model_stream};
use serde_json::Value;

use crate::continuity::AnthropicContinuity;
use crate::json::{opt_str, str_field, u32_field};

mod values;

use values::{
    block_citations, citation_of, finish_reason, provider_result_tool, stream_error, usage_of_with,
};

/// Maps the vendor `SSE` stream into core stream events.
pub(crate) fn map(
    sse: SseStream,
    continuity: AnthropicContinuity,
    quirks: &norte_http::Quirks,
) -> ModelStream {
    let mut decoder = Decoder::new(continuity, quirks);
    decode_model_stream(
        sse,
        norte_http::Ending::from_termination(quirks.iter().find_map(|quirk| match quirk {
            norte_http::Quirk::StreamTermination(termination) => Some(*termination),
            _ => None,
        })),
        move |event| decoder.decode(&event.data),
    )
}

#[derive(Clone, Debug)]
struct ReasoningState {
    text: String,
    signature: String,
    redacted: bool,
}

#[derive(Clone, Debug)]
struct Decoder {
    continuity: AnthropicContinuity,
    calls: BTreeMap<u32, CallId>,
    reasoning: BTreeMap<u32, ReasoningState>,
    opaque: BTreeMap<u32, (Value, String)>,
    /// Provider-executed tool calls by their vendor id, so a following result
    /// block can be correlated with the call that produced it.
    vendor_tools: BTreeMap<String, (CallId, String)>,
    /// The vendor's usage payloads, merged as they arrive: Anthropic reports the
    /// input and the cache counters on `message_start` and the output on
    /// `message_delta`, so the object is only complete at the end of the stream.
    /// The neutral counters are read out of it on demand, and whatever no
    /// counter claims stays in [`Usage::vendor`] instead of being dropped.
    reported: Value,
    /// The counters this wire spells its own way, if it declares any.
    usage_aliases: Option<std::collections::BTreeMap<String, String>>,
}

impl Decoder {
    fn new(continuity: AnthropicContinuity, quirks: &norte_http::Quirks) -> Self {
        let usage_aliases = quirks.iter().find_map(|quirk| match quirk {
            norte_http::Quirk::UsageFieldAliases { fields } => Some(fields.clone()),
            _ => None,
        });
        Self {
            continuity,
            calls: BTreeMap::new(),
            reasoning: BTreeMap::new(),
            opaque: BTreeMap::new(),
            vendor_tools: BTreeMap::new(),
            reported: Value::Object(serde_json::Map::new()),
            usage_aliases,
        }
    }

    fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        let value: Value = serde_json::from_str(data)?;
        match str_field(&value, "type")? {
            "message_start" => Ok(self.message_start(&value)),
            "content_block_start" => self.block_start(&value),
            "content_block_delta" => self.block_delta(&value),
            "content_block_stop" => self.block_stop(&value),
            "message_delta" => Ok(self.message_delta(&value)),
            "error" => Err(stream_error(&value)),
            _ => Ok(Vec::new()),
        }
    }

    fn message_start(&mut self, value: &Value) -> Vec<StreamEvent> {
        let message = value.get("message").unwrap_or(value);
        if let Some(usage) = message.get("usage") {
            self.merge_usage(usage);
        }
        let mut events = Vec::new();
        let model = opt_str(message, "model").filter(|model| !model.is_empty());
        let response_id = opt_str(message, "id").filter(|id| !id.is_empty());
        if model.is_some() || response_id.is_some() {
            events.push(StreamEvent::ResponseMetadata {
                http_status: None,
                retry_count: None,
                resolved_model: model.map(ToOwned::to_owned),
                provider_request_id: None,
                provider_response_id: response_id.map(ToOwned::to_owned),
            });
        }
        events.push(StreamEvent::Usage(self.usage()));
        events
    }

    fn block_start(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field(value, "index")?;
        let block = value
            .get("content_block")
            .ok_or_else(|| Error::Codec("anthropic wire: missing content_block".to_owned()))?;
        match opt_str(block, "type") {
            Some("text") => {
                let mut events = vec![StreamEvent::TextStart { index }];
                events.extend(block_citations(index, block));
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

    fn tool_use(&mut self, index: u32, block: &Value) -> Result<Vec<StreamEvent>> {
        let call_id = CallId::new();
        self.calls.insert(index, call_id);
        let name = opt_str(block, "name").unwrap_or_default().to_owned();
        let mut events = vec![StreamEvent::ToolCallStart {
            index,
            call_id,
            name,
        }];
        if let Some(vendor) = opt_str(block, "id") {
            events.push(StreamEvent::Continuity {
                index,
                fragment: self
                    .continuity
                    .fragment(&serde_json::json!({ "tool_use_id": vendor }))?,
            });
        }
        Ok(events)
    }

    fn block_delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field(value, "index")?;
        let delta = value
            .get("delta")
            .ok_or_else(|| Error::Codec("anthropic wire: missing delta".to_owned()))?;
        match opt_str(delta, "type") {
            Some("text_delta") => Ok(vec![StreamEvent::TextDelta {
                index,
                text: str_field(delta, "text")?.to_owned(),
            }]),
            Some("input_json_delta") => {
                let partial = str_field(delta, "partial_json")?.to_owned();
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
                    citation: citation_of(citation),
                }])
            }
            Some("thinking_delta") => {
                let text = str_field(delta, "thinking")?.to_owned();
                if let Some(state) = self.reasoning.get_mut(&index) {
                    state.text.push_str(&text);
                }
                Ok(vec![StreamEvent::ReasoningDelta { index, text }])
            }
            Some("signature_delta") => {
                let signature = str_field(delta, "signature")?.to_owned();
                if let Some(state) = self.reasoning.get_mut(&index) {
                    if !state.redacted {
                        state.signature.push_str(&signature);
                    }
                }
                Ok(Vec::new())
            }
            _ => Ok(Vec::new()),
        }
    }

    fn block_stop(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field(value, "index")?;
        if let Some(state) = self.reasoning.remove(&index) {
            let block = if state.redacted {
                serde_json::json!({ "type": "redacted_thinking", "data": state.signature })
            } else {
                serde_json::json!({
                    "type": "thinking",
                    "thinking": state.text,
                    "signature": state.signature,
                })
            };
            return Ok(vec![StreamEvent::Continuity {
                index,
                fragment: self.continuity.fragment(&block)?,
            }]);
        }
        if let Some((mut block, buffer)) = self.opaque.remove(&index) {
            if !buffer.is_empty() {
                if let Ok(input) = serde_json::from_str::<Value>(&buffer) {
                    if let Value::Object(fields) = &mut block {
                        fields.insert("input".to_owned(), input);
                    }
                }
            }
            if let Some(event) = self.provider_event(index, &block) {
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

    /// Maps a provider-executed block (`server_tool_use` / `mcp_tool_use` and the
    /// `*_tool_result` families) onto a typed event. The verbatim block is still
    /// carried as a continuity fragment, so replay stays byte-exact (FR-ADP-3).
    fn provider_event(&mut self, index: u32, block: &Value) -> Option<StreamEvent> {
        let kind = opt_str(block, "type")?;
        if matches!(kind, "server_tool_use" | "mcp_tool_use") {
            let name = opt_str(block, "name").unwrap_or_default().to_owned();
            let call_id = CallId::new();
            if let Some(vendor) = opt_str(block, "id") {
                self.vendor_tools
                    .insert(vendor.to_owned(), (call_id, name.clone()));
            }
            return Some(StreamEvent::ProviderToolCall {
                index,
                call_id,
                tool: ProviderTool {
                    namespace: "anthropic".to_owned(),
                    name,
                },
                input: block.get("input").cloned().unwrap_or(Value::Null),
            });
        }
        if !kind.ends_with("_tool_result") {
            return None;
        }
        let (call_id, name) = opt_str(block, "tool_use_id")
            .and_then(|vendor| self.vendor_tools.get(vendor).cloned())
            .unwrap_or_else(|| (CallId::new(), provider_result_tool(kind).to_owned()));
        Some(StreamEvent::ProviderToolResult {
            index,
            call_id,
            tool: ProviderTool {
                namespace: "anthropic".to_owned(),
                name,
            },
            output: block
                .get("content")
                .cloned()
                .unwrap_or_else(|| block.clone()),
            citations: Vec::new(),
        })
    }

    fn message_delta(&mut self, value: &Value) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if let Some(usage) = value.get("usage") {
            self.merge_usage(usage);
            events.push(StreamEvent::Usage(self.usage()));
        }
        if let Some(reason) = value
            .get("delta")
            .and_then(|delta| opt_str(delta, "stop_reason"))
        {
            events.push(StreamEvent::Finish(finish_reason(reason)));
        }
        events
    }

    /// The neutral reading of the merged payload reported so far.
    fn usage(&self) -> Usage {
        usage_of_with(&self.reported, self.usage_aliases.as_ref())
    }

    /// Folds one usage payload into the merged one. The neutral counters are not
    /// read here: the payload is only complete at the end of the stream, and
    /// reading it once is what keeps an adapter from claiming a field twice.
    fn merge_usage(&mut self, usage: &Value) {
        crate::json::merge(&mut self.reported, usage);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/messages/stream/tests.rs"]
mod tests;
