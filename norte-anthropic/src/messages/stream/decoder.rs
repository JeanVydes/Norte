//! The decoder: its state, and how one vendor event dispatches.

use std::collections::BTreeMap;

use norte_core::{CallId, ModelStream, Result, StreamEvent, Usage};
use norte_http::{SseStream, decode_model_stream};
use serde_json::Value;

use crate::continuity::AnthropicContinuity;
use crate::messages::provider::ProviderTools;

use super::reasoning::ReasoningState;
use super::values::stream_error;
use crate::messages::{
    finish_reason,
    usage::{NativeUsage, usage_aliases},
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
pub(super) struct Decoder {
    pub(super) continuity: AnthropicContinuity,
    pub(super) calls: BTreeMap<u32, CallId>,
    pub(super) reasoning: BTreeMap<u32, ReasoningState>,
    pub(super) opaque: BTreeMap<u32, (Value, String)>,
    /// Provider-executed tool calls by their vendor id, so a following result
    /// block can be correlated with the call that produced it.
    pub(super) vendor_tools: ProviderTools,
    /// The vendor's usage payloads, merged as they arrive: Anthropic reports the
    /// input and the cache counters on `message_start` and the output on
    /// `message_delta`, so the object is only complete at the end of the stream.
    /// The neutral counters are read out of it on demand, and whatever no
    /// counter claims stays in [`Usage::vendor`] instead of being dropped.
    reported: NativeUsage,
    /// The counters this wire spells its own way, if it declares any.
    usage_aliases: Option<BTreeMap<String, String>>,
}

impl Decoder {
    pub(super) fn new(continuity: AnthropicContinuity, quirks: &norte_http::Quirks) -> Self {
        let usage_aliases = usage_aliases(quirks).cloned();
        Self {
            continuity,
            calls: BTreeMap::new(),
            reasoning: BTreeMap::new(),
            opaque: BTreeMap::new(),
            vendor_tools: ProviderTools::default(),
            reported: NativeUsage::default(),
            usage_aliases,
        }
    }

    pub(super) fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        let value: Value = serde_json::from_str(data)?;
        match norte_core::wire::str_field("anthropic", &value, "type")? {
            "message_start" => self.message_start(&value),
            "content_block_start" => self.block_start(&value),
            "content_block_delta" => self.block_delta(&value),
            "content_block_stop" => self.block_stop(&value),
            "message_delta" => self.message_delta(&value),
            "error" => Err(stream_error(&value)),
            _ => Ok(Vec::new()),
        }
    }

    fn message_start(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let message = value.get("message").unwrap_or(value);
        if let Some(usage) = message.get("usage") {
            self.reported.merge(serde::Deserialize::deserialize(usage)?);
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
                provider_conversation_id: None,
            });
        }
        events.push(StreamEvent::Usage(self.usage()));
        Ok(events)
    }

    fn message_delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let mut events = Vec::new();
        if let Some(usage) = value.get("usage") {
            self.reported.merge(serde::Deserialize::deserialize(usage)?);
            events.push(StreamEvent::Usage(self.usage()));
        }
        if let Some(reason) = value
            .get("delta")
            .and_then(|delta| norte_core::wire::opt_str(delta, "stop_reason"))
        {
            events.push(StreamEvent::Finish(finish_reason(reason)));
        }
        Ok(events)
    }

    /// The neutral reading of the merged payload reported so far.
    fn usage(&self) -> Usage {
        self.reported.clone().normalize(self.usage_aliases.as_ref())
    }
}
