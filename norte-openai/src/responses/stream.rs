use std::collections::BTreeMap;

use base64::Engine as _;
use norte_core::{
    CallId, Citation, CitationSource, Error, ExtensionPart, FinishReason, LogprobAlternative,
    LogprobValue, MediaKind, MediaMetadata, MimeType, ModelStream, Part, ProviderError,
    ProviderErrorKind, ProviderId, ProviderTool, ReasoningVisibility, RefusalPart, Result,
    StreamEvent, TokenLogprob, Usage, VendorUsage,
};
use norte_http::{SseStream, decode_model_stream};
use serde_json::Value;

use crate::continuity::OpenAiContinuity;
use crate::json::{opt_str, str_field, u32_field};

/// The audio-output events carry no index, so the single audio stream is pinned
/// to a fixed part index well clear of the item indices.
const AUDIO_INDEX: u32 = 10_000;
/// The Responses wire streams raw 16-bit little-endian PCM at 24 kHz.
const AUDIO_MIME: &str = "audio/pcm16";

/// Maps the vendor `SSE` stream into core stream events.
pub(crate) fn map(sse: SseStream, continuity: OpenAiContinuity) -> ModelStream {
    let mut decoder = Decoder::new(continuity);
    decode_model_stream(sse, move |event| decoder.decode(&event.data))
}

#[derive(Clone, Debug)]
struct Decoder {
    continuity: OpenAiContinuity,
    calls: BTreeMap<u32, CallId>,
    started_reasoning: BTreeMap<u32, ReasoningVisibility>,
    saw_tool_call: bool,
    audio_started: bool,
    audio_transcript: String,
}

impl Decoder {
    fn new(continuity: OpenAiContinuity) -> Self {
        Self {
            continuity,
            calls: BTreeMap::new(),
            started_reasoning: BTreeMap::new(),
            saw_tool_call: false,
            audio_started: false,
            audio_transcript: String::new(),
        }
    }

    fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        if data == "[DONE]" {
            return Ok(Vec::new());
        }
        let value: Value = serde_json::from_str(data)?;
        match str_field(&value, "type")? {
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
        let index = u32_field(value, "output_index")?;
        let item = item_of(value)?;
        match opt_str(item, "type") {
            Some("function_call") => {
                let call_id = CallId::new();
                self.calls.insert(index, call_id);
                self.saw_tool_call = true;
                let name = str_field(item, "name")?.to_owned();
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
        let index = u32_field(value, "output_index")?;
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
            other => self.provider_item(index, other, item),
        }
    }

    /// Types a provider-executed output item (web search, file search, code
    /// interpreter, MCP, …) while keeping the verbatim item in continuity, so
    /// replay stays byte-exact (FR-ADP-3). Items with no typed mapping stay
    /// opaque `Extension` parts.
    fn provider_item(&self, index: u32, kind: &str, item: &Value) -> Result<Vec<StreamEvent>> {
        let Some((name, is_result)) = provider_kind(kind) else {
            return Ok(vec![StreamEvent::Part {
                index,
                part: Part::Extension(ExtensionPart {
                    namespace: "openai".to_owned(),
                    data: item.clone(),
                }),
            }]);
        };
        let tool = ProviderTool {
            namespace: "openai".to_owned(),
            name: name.to_owned(),
        };
        let call_id = CallId::new();
        let event = if is_result {
            StreamEvent::ProviderToolResult {
                index,
                call_id,
                tool,
                output: item.clone(),
                citations: Vec::new(),
            }
        } else {
            StreamEvent::ProviderToolCall {
                index,
                call_id,
                tool,
                input: item.clone(),
            }
        };
        Ok(vec![
            StreamEvent::Continuity {
                index,
                fragment: self.continuity.fragment(item)?,
            },
            event,
        ])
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
        let index = u32_field(value, "output_index")?;
        let mut events = vec![StreamEvent::TextDelta {
            index,
            text: str_field(value, "delta")?.to_owned(),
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
        let index = u32_field(value, "output_index")?;
        let text = str_field(value, "delta")?.to_owned();
        let mut events = Vec::new();
        if self.started_reasoning.insert(index, visibility).is_none() {
            events.push(StreamEvent::ReasoningStart { index, visibility });
        }
        events.push(StreamEvent::ReasoningDelta { index, text });
        Ok(events)
    }

    fn arguments_delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let index = u32_field(value, "output_index")?;
        let arguments = str_field(value, "delta")?.to_owned();
        let call_id = *self.calls.entry(index).or_default();
        self.saw_tool_call = true;
        Ok(vec![StreamEvent::ToolCallDelta {
            index,
            call_id,
            name: None,
            arguments,
        }])
    }

    /// Maps a URL/file citation annotation onto the neutral [`Citation`].
    fn annotation(value: &Value) -> Vec<StreamEvent> {
        let Ok(index) = u32_field(value, "output_index") else {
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
            index: u32_field(value, "output_index")?,
            part: Part::Refusal(RefusalPart {
                text: str_field(value, "refusal")?.to_owned(),
            }),
        }])
    }

    fn refusal_delta(value: &Value) -> Result<Vec<StreamEvent>> {
        Ok(vec![StreamEvent::RefusalDelta {
            index: u32_field(value, "output_index")?,
            text: str_field(value, "delta")?.to_owned(),
        }])
    }

    fn audio_delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let bytes = crate::json::base64_decode(str_field(value, "delta")?)?;
        let mut events = Vec::new();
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
        Ok(events)
    }

    fn audio_done(&mut self) -> Vec<StreamEvent> {
        if !self.audio_started {
            return Vec::new();
        }
        self.audio_started = false;
        let mut events = Vec::new();
        if !self.audio_transcript.is_empty() {
            let mut metadata = MediaMetadata::default();
            metadata.transcript = Some(std::mem::take(&mut self.audio_transcript));
            events.push(StreamEvent::MediaMetadata {
                index: AUDIO_INDEX,
                metadata,
            });
        }
        events.push(StreamEvent::MediaChunk {
            index: AUDIO_INDEX,
            bytes: Vec::new(),
            last: true,
        });
        events
    }

    fn transcript_delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        self.audio_transcript.push_str(str_field(value, "delta")?);
        Ok(Vec::new())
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

fn response_model_metadata(value: &Value) -> Vec<StreamEvent> {
    let response = value.get("response").unwrap_or(value);
    let model = opt_str(response, "model").filter(|model| !model.is_empty());
    // The Responses envelope carries its own id, `resp_...`, once the response
    // exists: `response.created` opens with it and every later event repeats it.
    let response_id = opt_str(response, "id").filter(|id| !id.is_empty());
    if model.is_none() && response_id.is_none() {
        return Vec::new();
    }
    vec![StreamEvent::ResponseMetadata {
        http_status: None,
        retry_count: None,
        resolved_model: model.map(ToOwned::to_owned),
        provider_request_id: None,
        provider_response_id: response_id.map(ToOwned::to_owned),
    }]
}

/// Surfaces the probabilities the vendor reported for one output-text delta
/// (FR-LP-3). Informational: the accumulator drops the event, so nothing here
/// reaches the committed message.
fn logprobs_event(value: &Value, index: u32) -> Option<StreamEvent> {
    let entries: Vec<TokenLogprob> = value.as_array()?.iter().filter_map(token_logprob).collect();
    (!entries.is_empty()).then_some(StreamEvent::Logprobs { index, entries })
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

/// Maps one output-text annotation onto the neutral [`Citation`].
fn citation_of(annotation: &Value) -> Citation {
    match opt_str(annotation, "type").unwrap_or_default() {
        "url_citation" => Citation {
            source: opt_str(annotation, "url").map_or_else(
                || extension_citation(annotation),
                |url| CitationSource::Url(url.to_owned()),
            ),
            title: opt_str(annotation, "title").map(ToOwned::to_owned),
        },
        "file_citation" | "container_file_citation" | "file_path" => file_citation(annotation),
        _ => Citation {
            source: extension_citation(annotation),
            title: None,
        },
    }
}

fn file_citation(annotation: &Value) -> Citation {
    let title = opt_str(annotation, "filename").map(ToOwned::to_owned);
    if let (Some(file_id), Ok(provider)) =
        (opt_str(annotation, "file_id"), ProviderId::new("openai"))
    {
        Citation {
            source: CitationSource::ProviderFile {
                provider,
                file_id: file_id.to_owned(),
            },
            title,
        }
    } else {
        Citation {
            source: extension_citation(annotation),
            title,
        }
    }
}

fn extension_citation(annotation: &Value) -> CitationSource {
    CitationSource::Extension {
        namespace: "openai".to_owned(),
        data: annotation.clone(),
    }
}

fn item_of(value: &Value) -> Result<&Value> {
    value
        .get("item")
        .ok_or_else(|| Error::Codec("openai wire: output item event has no item".to_owned()))
}

/// The neutral tool name and role of an `OpenAI` provider-executed output item.
/// `true` means the item is a completed execution (a result); `false` means it
/// is the invocation only (a call). Items the host executes, or that carry no
/// provider-tool meaning, have no mapping.
fn provider_kind(kind: &str) -> Option<(&'static str, bool)> {
    Some(match kind {
        "web_search_call" => ("web_search", false),
        "mcp_approval_request" => ("mcp_approval_request", false),
        "file_search_call" => ("file_search", true),
        "code_interpreter_call" => ("code_interpreter", true),
        "mcp_call" => ("mcp", true),
        "mcp_list_tools" => ("mcp_list_tools", true),
        _ => return None,
    })
}

fn reasoning_visibility(item: &Value) -> ReasoningVisibility {
    let has_summary = item
        .get("summary")
        .and_then(Value::as_array)
        .is_some_and(|parts| {
            parts
                .iter()
                .any(|part| opt_str(part, "text").is_some_and(|text| !text.is_empty()))
        });
    if has_summary {
        ReasoningVisibility::Summary
    } else {
        ReasoningVisibility::Redacted
    }
}

fn summary_text(item: &Value) -> String {
    item.get("summary")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| opt_str(part, "text"))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn image_output(index: u32, item: &Value) -> Result<Vec<StreamEvent>> {
    let Some(encoded) = opt_str(item, "result") else {
        return Ok(Vec::new());
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| Error::Codec(format!("openai image output: {error}")))?;
    let mut metadata = MediaMetadata::default();
    if let Some(size) = opt_str(item, "size") {
        let (width, height) = parse_size(size);
        metadata.width = width;
        metadata.height = height;
    }
    Ok(vec![
        StreamEvent::MediaStart {
            index,
            kind: MediaKind::Image,
            mime: MimeType::new("image/png")?,
            metadata: metadata.clone(),
        },
        StreamEvent::MediaChunk {
            index,
            bytes,
            last: true,
        },
    ])
}

fn parse_size(size: &str) -> (Option<u32>, Option<u32>) {
    let Some((width, height)) = size.split_once('x') else {
        return (None, None);
    };
    (width.trim().parse().ok(), height.trim().parse().ok())
}

fn usage_of(response: &Value) -> Usage {
    let Some(usage) = response.get("usage") else {
        return Usage::default();
    };
    let mut vendor = VendorUsage::new(usage);
    let mut mapped = Usage::default();
    mapped.input_tokens = vendor.take(&["input_tokens"]);
    mapped.output_tokens = vendor.take(&["output_tokens"]);
    mapped.reasoning_tokens = vendor.take(&["output_tokens_details", "reasoning_tokens"]);
    mapped.cache_read_tokens = vendor.take(&["input_tokens_details", "cached_tokens"]);
    mapped.cache_write_tokens = vendor.take(&["input_tokens_details", "cache_write_tokens"]);
    mapped.vendor = vendor.remainder();
    mapped
}

fn failed_error(value: &Value) -> Error {
    let response = value.get("response").unwrap_or(value);
    let error = response.get("error").unwrap_or(response);
    let message = opt_str(error, "message").unwrap_or("openai response failed");
    provider(message, opt_str(error, "code"))
}

fn stream_error(value: &Value) -> Error {
    let message = opt_str(value, "message").unwrap_or("openai stream error");
    provider(message, opt_str(value, "code"))
}

fn provider(message: &str, code: Option<&str>) -> Error {
    let mut provider = ProviderError::new(ProviderErrorKind::Other, message.to_owned());
    if let Some(code) = code {
        provider = provider.with_code(code.to_owned());
    }
    Error::provider(provider)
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
