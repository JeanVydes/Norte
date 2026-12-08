//! The decoder of the `Chat Completions` stream: one vendor chunk in, neutral
//! events out.
//!
//! Each responsibility is its own module beside this one: the reasoning shape
//! ([`reasoning`]), the usage counters ([`usage`]), the tool calls ([`tools`])
//! and the audio output ([`audio`]). This file reads the envelope and calls
//! them.

use norte_core::{
    Citation, CitationSource, Error, FinishReason, ModelStream, ReasoningVisibility, Result,
    StreamEvent, TokenLogprob,
};
use norte_http::{Ending, Quirk, Quirks, SseStream, decode_model_stream};
use serde_json::Value;

use crate::continuity::OpenAiContinuity;
use crate::json::opt_str;
use crate::stream_shared::{provider_error, token_logprob};

use self::audio::AudioStream;
use self::reasoning::{Reads, ReasoningReader};
use self::tools::ToolCalls;
use self::usage::UsageReader;

mod audio;
mod reasoning;
mod tools;
mod usage;

const REASONING_INDEX: u32 = 0;
const TEXT_INDEX: u32 = 1;
const REFUSAL_INDEX: u32 = 2;

/// Maps the vendor `SSE` stream into core stream events.
///
/// The framing is already decoded when the events get here: a wire that sends
/// newline-delimited `JSON` is opened through the same `SSE` shape by the HTTP
/// layer, which reads the profile's own framing quirk.
pub(crate) fn map(sse: SseStream, continuity: OpenAiContinuity, quirks: &Quirks) -> ModelStream {
    let mut decoder = Decoder::new(continuity, quirks);
    decode_model_stream(
        sse,
        Ending::from_termination(quirks.iter().find_map(|quirk| match quirk {
            Quirk::StreamTermination(termination) => Some(*termination),
            _ => None,
        })),
        move |event| decoder.decode(&event.data),
    )
}

#[derive(Clone, Debug)]
struct Decoder {
    continuity: OpenAiContinuity,
    /// Where the vendor keeps opaque material of a tool call, if it keeps any.
    continuity_path: Option<String>,
    reasoning: ReasoningReader,
    reasoning_started: bool,
    tools: ToolCalls,
    audio: AudioStream,
    usage: UsageReader,
}

impl Decoder {
    fn new(continuity: OpenAiContinuity, quirks: &Quirks) -> Self {
        let continuity_path = quirks.iter().find_map(|quirk| match quirk {
            Quirk::ToolCallContinuityField { path } => Some(path.clone()),
            _ => None,
        });
        Self {
            reasoning: ReasoningReader::new(quirks),
            tools: ToolCalls::new(quirks.contains(&Quirk::ToolCallIndexOptional)),
            usage: UsageReader::new(quirks),
            continuity,
            continuity_path,
            reasoning_started: false,
            audio: AudioStream::default(),
        }
    }

    fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        if data == "[DONE]" {
            let mut events = Vec::new();
            self.release(&mut events)?;
            events.extend(self.audio.flush());
            return Ok(events);
        }
        let value: Value = serde_json::from_str(data)?;
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
            return Err(stream_error(error));
        }
        let mut events = Vec::new();
        self.envelope(&value, &mut events);
        for choice in value
            .get("choices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(delta) = choice.get("delta") {
                self.delta(delta, &mut events)?;
            }
            if let Some(logprobs) = choice.get("logprobs").filter(|value| !value.is_null()) {
                push_logprobs(logprobs, &mut events);
            }
            if let Some(finish) = choice.get("finish_reason").and_then(Value::as_str) {
                self.release(&mut events)?;
                events.extend(self.audio.flush());
                events.push(StreamEvent::Finish(finish_reason(finish)));
            }
        }
        Ok(events)
    }

    /// Writes what a delta yielded: the visible text first, then each reasoning
    /// entry behind its start event, then the opaque blocks as continuity.
    ///
    /// # Errors
    ///
    /// Returns a codec error when a continuity fragment cannot be built.
    fn emit(&mut self, reads: Reads, events: &mut Vec<StreamEvent>) -> Result<()> {
        if let Some(text) = reads.text.filter(|text| !text.is_empty()) {
            events.push(StreamEvent::TextDelta {
                index: TEXT_INDEX,
                text,
            });
        }
        for text in reads.reasoning {
            if !self.reasoning_started {
                self.reasoning_started = true;
                events.push(StreamEvent::ReasoningStart {
                    index: REASONING_INDEX,
                    visibility: ReasoningVisibility::Full,
                });
            }
            events.push(StreamEvent::ReasoningDelta {
                index: REASONING_INDEX,
                text,
            });
        }
        for block in reads.opaque {
            events.push(StreamEvent::Continuity {
                index: REASONING_INDEX,
                fragment: self.continuity.fragment(&block)?,
            });
        }
        Ok(())
    }

    /// Releases what the reasoning reader held back for a marker that never
    /// arrived, so the end of the stream loses nothing.
    ///
    /// # Errors
    ///
    /// Returns a codec error when a continuity fragment cannot be built.
    fn release(&mut self, events: &mut Vec<StreamEvent>) -> Result<()> {
        let tail = self.reasoning.finish();
        if tail.is_empty() {
            return Ok(());
        }
        self.emit(tail, events)
    }

    /// The metadata and usage a chunk carries outside its choices.
    fn envelope(&mut self, value: &Value, events: &mut Vec<StreamEvent>) {
        let model = opt_str(value, "model").filter(|model| !model.is_empty());
        let response_id = opt_str(value, "id").filter(|id| !id.is_empty());
        if model.is_some() || response_id.is_some() {
            events.push(StreamEvent::ResponseMetadata {
                http_status: None,
                retry_count: None,
                resolved_model: model.map(ToOwned::to_owned),
                provider_request_id: None,
                provider_response_id: response_id.map(ToOwned::to_owned),
            });
        }
        if let Some(usage) = value.get("usage").filter(|usage| !usage.is_null()) {
            events.push(StreamEvent::Usage(self.usage.read(usage)));
        }
    }

    fn delta(&mut self, delta: &Value, events: &mut Vec<StreamEvent>) -> Result<()> {
        let reads = self.reasoning.read(delta);
        self.emit(reads, events)?;
        if let Some(text) = opt_str(delta, "refusal").filter(|text| !text.is_empty()) {
            events.push(StreamEvent::RefusalDelta {
                index: REFUSAL_INDEX,
                text: text.to_owned(),
            });
        }
        if let Some(annotations) = delta.get("annotations").and_then(Value::as_array) {
            for annotation in annotations {
                if let Some(citation) = chat_citation(annotation) {
                    events.push(StreamEvent::Citation {
                        index: TEXT_INDEX,
                        citation,
                    });
                }
            }
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                self.tools.read(
                    &self.continuity,
                    self.continuity_path.as_deref(),
                    call,
                    events,
                )?;
            }
        }
        if let Some(call) = delta.get("function_call").filter(|call| !call.is_null()) {
            self.tools.read_legacy(call, events);
        }
        if let Some(audio) = delta.get("audio").filter(|audio| !audio.is_null()) {
            self.audio.read(audio, events)?;
        }
        Ok(())
    }
}

/// Surfaces the probabilities the vendor reported for the text and refusal
/// parts of one chunk (FR-LP-3). Informational: the accumulator drops the
/// event, so nothing here reaches the committed message.
fn push_logprobs(value: &Value, events: &mut Vec<StreamEvent>) {
    for (field, index) in [("content", TEXT_INDEX), ("refusal", REFUSAL_INDEX)] {
        let Some(entries) = value.get(field).and_then(Value::as_array) else {
            continue;
        };
        let entries: Vec<TokenLogprob> = entries.iter().filter_map(token_logprob).collect();
        if !entries.is_empty() {
            events.push(StreamEvent::Logprobs { index, entries });
        }
    }
}

/// Maps one chat-completions annotation onto the neutral [`Citation`].
fn chat_citation(annotation: &Value) -> Option<Citation> {
    let source = match opt_str(annotation, "type")? {
        "url_citation" => {
            let body = annotation.get("url_citation")?;
            let url = opt_str(body, "url")?;
            CitationSource::Url(url.to_owned())
        }
        _ => CitationSource::Extension {
            namespace: "openai".to_owned(),
            data: annotation.clone(),
        },
    };
    let body = annotation.get("url_citation").unwrap_or(annotation);
    Some(Citation {
        source,
        title: opt_str(body, "title").map(ToOwned::to_owned),
    })
}

fn finish_reason(reason: &str) -> FinishReason {
    match reason {
        "stop" => FinishReason::Stop,
        "length" => FinishReason::Length,
        "tool_calls" | "function_call" => FinishReason::ToolCalls,
        "content_filter" => FinishReason::ContentFilter,
        other => FinishReason::Other(other.to_owned()),
    }
}

fn stream_error(error: &Value) -> Error {
    provider_error(
        opt_str(error, "message").unwrap_or("openai stream error"),
        opt_str(error, "code"),
    )
}

/// A stateful entry point the `fuzz` crate drives with arbitrary `SSE` payloads.
///
/// Enabled by the `fuzz` feature. It is not part of the supported API.
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub struct FuzzChat {
    decoder: Decoder,
}

#[cfg(feature = "fuzz")]
impl FuzzChat {
    /// Creates a decoder bound to `continuity`, with no quirks: the fuzz target
    /// drives the reference wire.
    #[must_use]
    pub fn new(continuity: OpenAiContinuity) -> Self {
        Self {
            decoder: Decoder::new(continuity, &Quirks::new()),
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
