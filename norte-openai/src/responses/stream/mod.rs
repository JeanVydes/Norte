use std::collections::BTreeMap;

use norte_core::wire::{opt_str, str_field, u32_field};
use norte_core::{
    CallId, FinishReason, ModelStream, Part, ReasoningVisibility, RefusalPart, Result, StreamEvent,
};
use norte_http::{SseStream, decode_model_stream};
use serde_json::Value;

use crate::continuity::OpenAiContinuity;

mod audio;
mod envelope;
mod failure;
mod image;
mod provider;
mod reasoning;

use audio::AudioStream;
pub(crate) use envelope::response_model_metadata;
use envelope::{citation_of, usage_of};
use failure::{failed_error, logprobs_event, stream_error};
use image::image_output;
use provider::{item_of, provider_item};
use reasoning::{reasoning_visibility, summary_text};

/// Maps the vendor `SSE` stream into core stream events.
pub(crate) fn map(sse: SseStream, continuity: OpenAiContinuity) -> ModelStream {
    let mut decoder = Decoder::new(continuity);
    decode_model_stream(sse, norte_http::Ending::default(), move |event| {
        decoder.decode(&event.data)
    })
}

#[derive(Clone, Debug)]
struct Decoder {
    continuity: OpenAiContinuity,
    calls: BTreeMap<u32, CallId>,
    started_reasoning: BTreeMap<u32, ReasoningVisibility>,
    saw_tool_call: bool,
    audio: AudioStream,
}

impl Decoder {
    fn new(continuity: OpenAiContinuity) -> Self {
        Self {
            continuity,
            calls: BTreeMap::new(),
            started_reasoning: BTreeMap::new(),
            saw_tool_call: false,
            audio: AudioStream::default(),
        }
    }

    fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        if data == "[DONE]" {
            return Ok(Vec::new());
        }
        let value: Value = serde_json::from_str(data)?;
        match str_field("openai", &value, "type")? {
            "response.created" => Ok(response_model_metadata(&value)),
            "response.output_item.added" => self.output_item_added(&value),
            "response.output_item.done" => self.output_item_done(&value),
            "response.output_text.delta" => Self::text_delta(&value),
            "response.reasoning_summary_text.delta" => {
                self.reasoning_delta(&value, ReasoningVisibility::Summary)
            }
            "response.reasoning_text.delta" => {
                self.reasoning_delta(&value, ReasoningVisibility::Full)
            }
            "response.function_call_arguments.delta" => self.arguments_delta(&value),
            "response.output_text.annotation.added" => Ok(Self::annotation(&value)),
            "response.refusal.delta" => Self::refusal_delta(&value),
            "response.refusal.done" => Self::refusal(&value),
            "response.audio.delta" => self.audio_delta(&value),
            "response.audio.done" => Ok(self.audio_done()),
            "response.audio.transcript.delta" => self.transcript_delta(&value),
            "response.completed" | "response.incomplete" => Ok(self.finish(&value)),
            "response.failed" => Err(failed_error(&value)),
            "error" => Err(stream_error(&value)),
            _ => Ok(Vec::new()),
        }
    }

    fn output_item_added(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field("openai", value, "output_index")?;
        let item = item_of(value)?;
        match opt_str(item, "type") {
            Some("function_call") => {
                let call_id = CallId::new();
                self.calls.insert(index, call_id);
                self.saw_tool_call = true;
                let name = str_field("openai", item, "name")?.to_owned();
                Ok(vec![StreamEvent::ToolCallStart {
                    index,
                    call_id,
                    name,
                }])
            }
            _ => Ok(Vec::new()),
        }
    }

    fn output_item_done(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field("openai", value, "output_index")?;
        let item = item_of(value)?;
        let Some(kind) = opt_str(item, "type") else {
            return Ok(Vec::new());
        };
        match kind {
            "reasoning" => self.reasoning_done(index, item),
            "function_call" => {
                let meta = serde_json::json!({
                    "call_id": opt_str(item, "call_id"),
                    "id": opt_str(item, "id"),
                });
                Ok(vec![
                    StreamEvent::Continuity {
                        index,
                        fragment: self.continuity.fragment(&meta)?,
                    },
                    StreamEvent::ToolCallDone { index },
                ])
            }
            "image_generation_call" => image_output(index, item),
            "message" => Ok(Vec::new()),
            // Provider-executed tool items are typed; anything else is replayed
            // to the same vendor verbatim.
            other => provider_item(&self.continuity, index, other, item),
        }
    }

    fn reasoning_done(&mut self, index: u32, item: &Value) -> Result<Vec<StreamEvent>> {
        let mut events = Vec::new();
        if let std::collections::btree_map::Entry::Vacant(slot) =
            self.started_reasoning.entry(index)
        {
            let visibility = reasoning_visibility(item);
            slot.insert(visibility);
            events.push(StreamEvent::ReasoningStart { index, visibility });
            let summary = summary_text(item);
            if !summary.is_empty() {
                events.push(StreamEvent::ReasoningDelta {
                    index,
                    text: summary,
                });
            }
        }
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(item)?,
        });
        Ok(events)
    }

    fn text_delta(value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field("openai", value, "output_index")?;
        let mut events = vec![StreamEvent::TextDelta {
            index,
            text: str_field("openai", value, "delta")?.to_owned(),
        }];
        if let Some(logprobs) = value.get("logprobs").filter(|value| !value.is_null()) {
            if let Some(event) = logprobs_event(logprobs, index) {
                events.push(event);
            }
        }
        Ok(events)
    }

    fn reasoning_delta(
        &mut self,
        value: &Value,
        visibility: ReasoningVisibility,
    ) -> Result<Vec<StreamEvent>> {
        let index = u32_field("openai", value, "output_index")?;
        let text = str_field("openai", value, "delta")?.to_owned();
        let mut events = Vec::new();
        if self.started_reasoning.insert(index, visibility).is_none() {
            events.push(StreamEvent::ReasoningStart { index, visibility });
        }
        events.push(StreamEvent::ReasoningDelta { index, text });
        Ok(events)
    }

    fn arguments_delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field("openai", value, "output_index")?;
        let arguments = str_field("openai", value, "delta")?.to_owned();
        let call_id = *self.calls.entry(index).or_default();
        self.saw_tool_call = true;
        Ok(vec![StreamEvent::ToolCallDelta {
            index,
            call_id,
            name: None,
            arguments,
        }])
    }

    /// Maps a URL/file citation annotation onto the neutral
    /// [`Citation`](norte_core::Citation).
    fn annotation(value: &Value) -> Vec<StreamEvent> {
        let Ok(index) = u32_field("openai", value, "output_index") else {
            return Vec::new();
        };
        let Some(annotation) = value.get("annotation").filter(|item| !item.is_null()) else {
            return Vec::new();
        };
        vec![StreamEvent::Citation {
            index,
            citation: citation_of(annotation),
        }]
    }

    fn refusal(value: &Value) -> Result<Vec<StreamEvent>> {
        Ok(vec![StreamEvent::Part {
            index: u32_field("openai", value, "output_index")?,
            part: Part::Refusal(RefusalPart {
                text: str_field("openai", value, "refusal")?.to_owned(),
            }),
        }])
    }

    fn refusal_delta(value: &Value) -> Result<Vec<StreamEvent>> {
        Ok(vec![StreamEvent::RefusalDelta {
            index: u32_field("openai", value, "output_index")?,
            text: str_field("openai", value, "delta")?.to_owned(),
        }])
    }

    fn audio_delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        self.audio.delta(value)
    }

    fn audio_done(&mut self) -> Vec<StreamEvent> {
        self.audio.done()
    }

    fn transcript_delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        self.audio.transcript(value)
    }

    fn finish(&self, value: &Value) -> Vec<StreamEvent> {
        let response = value.get("response").unwrap_or(value);
        let mut events = response_model_metadata(value);
        events.extend([
            StreamEvent::Usage(usage_of(response)),
            StreamEvent::Finish(self.finish_reason(response)),
        ]);
        events
    }

    fn finish_reason(&self, response: &Value) -> FinishReason {
        if self.saw_tool_call {
            return FinishReason::ToolCalls;
        }
        let status = opt_str(response, "status");
        let detail = response
            .get("incomplete_details")
            .and_then(|details| opt_str(details, "reason"));
        match (status, detail) {
            (Some("incomplete"), Some("content_filter")) => FinishReason::ContentFilter,
            (Some("incomplete"), _) => FinishReason::Length,
            _ => FinishReason::Stop,
        }
    }
}

/// A stateful entry point the `fuzz` crate drives with arbitrary `SSE` payloads.
///
/// Enabled by the `fuzz` feature. It is not part of the supported API.
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub struct FuzzResponses {
    decoder: Decoder,
}

#[cfg(feature = "fuzz")]
impl FuzzResponses {
    /// Creates a decoder bound to `continuity`.
    #[must_use]
    pub fn new(continuity: OpenAiContinuity) -> Self {
        Self {
            decoder: Decoder::new(continuity),
        }
    }

    /// Decodes one raw `SSE` `data` payload.
    ///
    /// # Errors
    ///
    /// Returns a codec error for malformed input.
    pub fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        self.decoder.decode(data)
    }
}
