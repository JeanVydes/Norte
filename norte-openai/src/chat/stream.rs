use std::collections::BTreeMap;

use norte_core::{
    CallId, Citation, CitationSource, Error, FinishReason, LogprobAlternative, LogprobValue,
    MediaKind, MediaMetadata, MimeType, ModelStream, ProviderError, ProviderErrorKind,
    ReasoningVisibility, Result, StreamEvent, TokenLogprob, Usage, VendorUsage,
};
use norte_http::{SseStream, decode_model_stream};
use serde_json::Value;

use crate::continuity::OpenAiContinuity;
use crate::json::{base64_decode, opt_str};

use super::AUDIO_ID_KEY;

const REASONING_INDEX: u32 = 0;
const TEXT_INDEX: u32 = 1;
const REFUSAL_INDEX: u32 = 2;
const AUDIO_INDEX: u32 = 3;
const TOOL_BASE: u32 = 1000;
const FUNCTION_CALL_INDEX: u32 = TOOL_BASE - 1;
/// Chat Completions streams output audio as raw 16-bit little-endian PCM.
const AUDIO_MIME: &str = "audio/pcm16";

/// Maps the vendor `SSE` stream into core stream events.
pub(crate) fn map(sse: SseStream, continuity: OpenAiContinuity) -> ModelStream {
    let mut decoder = Decoder::new(continuity);
    decode_model_stream(sse, move |event| decoder.decode(&event.data))
}

#[derive(Clone, Debug)]
struct ToolState {
    call_id: CallId,
    named: bool,
}

/// Tracks the deprecated `function_call` delta shape, which carries no id.
#[derive(Clone, Debug)]
struct LegacyCall {
    call_id: CallId,
    named: bool,
}

#[derive(Clone, Debug)]
struct Decoder {
    continuity: OpenAiContinuity,
    tools: BTreeMap<u32, ToolState>,
    legacy: Option<LegacyCall>,
    reasoning_started: bool,
    audio_started: bool,
    audio_id: Option<String>,
    audio_transcript: String,
}

impl Decoder {
    fn new(continuity: OpenAiContinuity) -> Self {
        Self {
            continuity,
            tools: BTreeMap::new(),
            legacy: None,
            reasoning_started: false,
            audio_started: false,
            audio_id: None,
            audio_transcript: String::new(),
        }
    }

    fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        if data == "[DONE]" {
            return Ok(self.flush_audio());
        }
        let value: Value = serde_json::from_str(data)?;
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
            return Err(stream_error(error));
        }
        let mut events = Vec::new();
        let model = opt_str(&value, "model").filter(|model| !model.is_empty());
        let response_id = opt_str(&value, "id").filter(|id| !id.is_empty());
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
            events.push(StreamEvent::Usage(usage_of(usage)));
        }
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
                events.extend(self.flush_audio());
                events.push(StreamEvent::Finish(finish_reason(finish)));
            }
        }
        Ok(events)
    }

    fn delta(&mut self, delta: &Value, events: &mut Vec<StreamEvent>) -> Result<()> {
        if let Some(text) = opt_str(delta, "content").filter(|text| !text.is_empty()) {
            events.push(StreamEvent::TextDelta {
                index: TEXT_INDEX,
                text: text.to_owned(),
            });
        }
        self.reasoning(delta, events);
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
        if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for call in tool_calls {
                self.tool_call(call, events)?;
            }
        }
        if let Some(call) = delta.get("function_call").filter(|call| !call.is_null()) {
            self.function_call(call, events);
        }
        if let Some(audio) = delta.get("audio").filter(|audio| !audio.is_null()) {
            self.audio(audio, events)?;
        }
        Ok(())
    }

    /// Streams audio output: the bytes become media chunks, while the vendor id
    /// and the transcript are settled into the part metadata when the block
    /// closes so an assistant turn can be replayed by reference.
    fn audio(&mut self, audio: &Value, events: &mut Vec<StreamEvent>) -> Result<()> {
        if self.audio_id.is_none() {
            self.audio_id = opt_str(audio, "id").map(ToOwned::to_owned);
        }
        if let Some(text) = opt_str(audio, "transcript").filter(|text| !text.is_empty()) {
            self.audio_transcript.push_str(text);
        }
        if let Some(data) = opt_str(audio, "data").filter(|data| !data.is_empty()) {
            let bytes = base64_decode(data)?;
            if !self.audio_started {
                self.audio_started = true;
                events.push(StreamEvent::MediaStart {
                    index: AUDIO_INDEX,
                    kind: MediaKind::Audio,
                    mime: MimeType::new(AUDIO_MIME)?,
                    metadata: MediaMetadata::default(),
                });
            }
            events.push(StreamEvent::MediaChunk {
                index: AUDIO_INDEX,
                bytes,
                last: false,
            });
        }
        Ok(())
    }

    fn flush_audio(&mut self) -> Vec<StreamEvent> {
        if !self.audio_started {
            return Vec::new();
        }
        self.audio_started = false;
        let mut metadata = MediaMetadata::default();
        if let Some(id) = self.audio_id.take() {
            metadata
                .extension
                .insert(AUDIO_ID_KEY.to_owned(), Value::String(id));
        }
        let transcript = std::mem::take(&mut self.audio_transcript);
        if !transcript.is_empty() {
            metadata.transcript = Some(transcript);
        }
        vec![
            StreamEvent::MediaMetadata {
                index: AUDIO_INDEX,
                metadata,
            },
            StreamEvent::MediaChunk {
                index: AUDIO_INDEX,
                bytes: Vec::new(),
                last: true,
            },
        ]
    }

    /// Maps the deprecated `function_call` delta shape, which carries the name
    /// and arguments without an id or index, onto a tool call so it is never
    /// dropped.
    fn function_call(&mut self, call: &Value, events: &mut Vec<StreamEvent>) {
        let name = opt_str(call, "name");
        let arguments = opt_str(call, "arguments").unwrap_or("");
        let call_id = if let Some(state) = &mut self.legacy {
            let call_id = state.call_id;
            if let Some(name) = name.filter(|_| !state.named) {
                state.named = true;
                events.push(StreamEvent::ToolCallDelta {
                    index: FUNCTION_CALL_INDEX,
                    call_id,
                    name: Some(name.to_owned()),
                    arguments: String::new(),
                });
            }
            call_id
        } else {
            let call_id = CallId::new();
            self.legacy = Some(LegacyCall {
                call_id,
                named: name.is_some(),
            });
            events.push(StreamEvent::ToolCallStart {
                index: FUNCTION_CALL_INDEX,
                call_id,
                name: name.unwrap_or_default().to_owned(),
            });
            call_id
        };
        if !arguments.is_empty() {
            events.push(StreamEvent::ToolCallDelta {
                index: FUNCTION_CALL_INDEX,
                call_id,
                name: None,
                arguments: arguments.to_owned(),
            });
        }
    }

    fn reasoning(&mut self, delta: &Value, events: &mut Vec<StreamEvent>) {
        let text = opt_str(delta, "reasoning_content")
            .or_else(|| opt_str(delta, "reasoning"))
            .filter(|text| !text.is_empty());
        let Some(text) = text else {
            return;
        };
        if !self.reasoning_started {
            self.reasoning_started = true;
            events.push(StreamEvent::ReasoningStart {
                index: REASONING_INDEX,
                visibility: ReasoningVisibility::Full,
            });
        }
        events.push(StreamEvent::ReasoningDelta {
            index: REASONING_INDEX,
            text: text.to_owned(),
        });
    }

    fn tool_call(&mut self, call: &Value, events: &mut Vec<StreamEvent>) -> Result<()> {
        let tool_index = call
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|index| u32::try_from(index).ok())
            .unwrap_or(0);
        let index = TOOL_BASE.saturating_add(tool_index);
        let function = call.get("function");
        let name = function
            .and_then(|function| function.get("name"))
            .and_then(Value::as_str);
        let arguments = function
            .and_then(|function| function.get("arguments"))
            .and_then(Value::as_str)
            .unwrap_or("");

        let call_id = if let Some(state) = self.tools.get(&tool_index) {
            state.call_id
        } else {
            let id = CallId::new();
            self.tools.insert(
                tool_index,
                ToolState {
                    call_id: id,
                    named: name.is_some(),
                },
            );
            events.push(StreamEvent::ToolCallStart {
                index,
                call_id: id,
                name: name.unwrap_or_default().to_owned(),
            });
            if let Some(vendor) = opt_str(call, "id") {
                events.push(StreamEvent::Continuity {
                    index,
                    fragment: self
                        .continuity
                        .fragment(&serde_json::json!({ "call_id": vendor }))?,
                });
            }
            id
        };

        if let Some(name) = name {
            if self
                .tools
                .get(&tool_index)
                .is_some_and(|state| !state.named)
            {
                if let Some(state) = self.tools.get_mut(&tool_index) {
                    state.named = true;
                }
                events.push(StreamEvent::ToolCallDelta {
                    index,
                    call_id,
                    name: Some(name.to_owned()),
                    arguments: String::new(),
                });
            }
        }
        if !arguments.is_empty() {
            events.push(StreamEvent::ToolCallDelta {
                index,
                call_id,
                name: None,
                arguments: arguments.to_owned(),
            });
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

/// Reads one vendor logprob entry, keeping any field the neutral vocabulary does
/// not model in `extension`. Without a token and a probability the entry is
/// dropped rather than guessed at.
fn token_logprob(value: &Value) -> Option<TokenLogprob> {
    let mut fields = value.as_object()?.clone();
    let Some(Value::String(token)) = fields.remove("token") else {
        return None;
    };
    let logprob = fields
        .remove("logprob")
        .and_then(|value| value.as_f64())
        .map(LogprobValue::new)?;
    let bytes = match fields.remove("bytes") {
        Some(Value::Array(bytes)) => Some(
            bytes
                .iter()
                .filter_map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                .collect(),
        ),
        _ => None,
    };
    let alternatives = match fields.remove("top_logprobs") {
        Some(Value::Array(top)) => top.iter().filter_map(alternative).collect(),
        _ => Vec::new(),
    };
    Some(TokenLogprob {
        token,
        logprob,
        bytes,
        alternatives,
        extension: fields.into_iter().collect(),
    })
}

/// Reads one runner-up token from a vendor top list.
fn alternative(value: &Value) -> Option<LogprobAlternative> {
    let mut fields = value.as_object()?.clone();
    let Some(Value::String(token)) = fields.remove("token") else {
        return None;
    };
    let logprob = fields
        .remove("logprob")
        .and_then(|value| value.as_f64())
        .map(LogprobValue::new)?;
    let bytes = match fields.remove("bytes") {
        Some(Value::Array(bytes)) => Some(
            bytes
                .iter()
                .filter_map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                .collect(),
        ),
        _ => None,
    };
    Some(LogprobAlternative {
        token,
        logprob,
        bytes,
        extension: fields.into_iter().collect(),
    })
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

/// Reads the vendor's usage object into the neutral counters, and keeps
/// everything the neutral vocabulary does not model in [`Usage::vendor`].
fn usage_of(usage: &Value) -> Usage {
    let mut vendor = VendorUsage::new(usage);
    let mut mapped = Usage::default();
    mapped.input_tokens = vendor.take(&["prompt_tokens"]);
    mapped.output_tokens = vendor.take(&["completion_tokens"]);
    mapped.reasoning_tokens = vendor.take(&["completion_tokens_details", "reasoning_tokens"]);
    mapped.cache_read_tokens = vendor.take(&["prompt_tokens_details", "cached_tokens"]);
    mapped.cache_write_tokens = vendor.take(&["prompt_tokens_details", "cache_write_tokens"]);
    mapped.audio_input_tokens = vendor.take(&["prompt_tokens_details", "audio_tokens"]);
    mapped.audio_output_tokens = vendor.take(&["completion_tokens_details", "audio_tokens"]);
    for (neutral, path) in [
        (
            "prompt_text_tokens",
            ["prompt_tokens_details", "text_tokens"],
        ),
        (
            "prompt_image_tokens",
            ["prompt_tokens_details", "image_tokens"],
        ),
        (
            "completion_text_tokens",
            ["completion_tokens_details", "text_tokens"],
        ),
        (
            "accepted_prediction_tokens",
            ["completion_tokens_details", "accepted_prediction_tokens"],
        ),
        (
            "rejected_prediction_tokens",
            ["completion_tokens_details", "rejected_prediction_tokens"],
        ),
    ] {
        if let Some(value) = vendor.take(&path) {
            mapped.extension.insert(neutral.to_owned(), value);
        }
    }
    mapped.vendor = vendor.remainder();
    mapped
}

fn stream_error(error: &Value) -> Error {
    let message = opt_str(error, "message").unwrap_or("openai stream error");
    let mut provider = ProviderError::new(ProviderErrorKind::Other, message.to_owned());
    if let Some(code) = opt_str(error, "code") {
        provider = provider.with_code(code.to_owned());
    }
    Error::provider(provider)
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
