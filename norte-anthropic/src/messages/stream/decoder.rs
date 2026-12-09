//! The decoder: its state, and how one vendor event dispatches.

use std::collections::BTreeMap;

use norte_core::{CallId, ModelStream, Result, StreamEvent, Usage};
use norte_http::{SseStream, decode_model_stream};
use serde_json::Value;

use crate::continuity::AnthropicContinuity;

use super::reasoning::ReasoningState;
use super::values::{finish_reason, stream_error, usage_of_with};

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
pub(super) struct Decoder {
    pub(super) continuity: AnthropicContinuity,
    pub(super) calls: BTreeMap<u32, CallId>,
    pub(super) reasoning: BTreeMap<u32, ReasoningState>,
    pub(super) opaque: BTreeMap<u32, (Value, String)>,
    /// Provider-executed tool calls by their vendor id, so a following result
    /// block can be correlated with the call that produced it.
    pub(super) vendor_tools: BTreeMap<String, (CallId, String)>,
    /// The vendor's usage payloads, merged as they arrive: Anthropic reports the
    /// input and the cache counters on `message_start` and the output on
    /// `message_delta`, so the object is only complete at the end of the stream.
    /// The neutral counters are read out of it on demand, and whatever no
    /// counter claims stays in [`Usage::vendor`] instead of being dropped.
    reported: Value,
    /// The counters this wire spells its own way, if it declares any.
    usage_aliases: Option<BTreeMap<String, String>>,
}

impl Decoder {
    pub(super) fn new(continuity: AnthropicContinuity, quirks: &norte_http::Quirks) -> Self {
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

    pub(super) fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        let value: Value = serde_json::from_str(data)?;
        match norte_core::wire::str_field("anthropic", &value, "type")? {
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
        let model = norte_core::wire::opt_str(message, "model").filter(|model| !model.is_empty());
        let response_id = norte_core::wire::opt_str(message, "id").filter(|id| !id.is_empty());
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

    fn message_delta(&mut self, value: &Value) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if let Some(usage) = value.get("usage") {
            self.merge_usage(usage);
            events.push(StreamEvent::Usage(self.usage()));
        }
        if let Some(reason) = value
            .get("delta")
            .and_then(|delta| norte_core::wire::opt_str(delta, "stop_reason"))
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
        norte_core::wire::merge(&mut self.reported, usage);
    }
}
