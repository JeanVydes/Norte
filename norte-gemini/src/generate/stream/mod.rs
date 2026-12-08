use std::collections::BTreeMap;

use norte_core::{
    CallId, Citation, CitationSource, Error, ExtensionPart, FinishReason, LogprobAlternative,
    LogprobValue, MediaKind, MediaMetadata, MediaPart, MediaSource, MimeType, ModelStream, Part,
    ProviderError, ProviderErrorKind, ProviderTool, ReasoningVisibility, Result, SafetyRating,
    StreamEvent, TokenLogprob, Usage, VendorUsage,
};
use norte_http::{SseStream, decode_model_stream};
use serde_json::{Value, json};

use crate::continuity::GeminiContinuity;
use crate::json::{base64_decode, opt_str};

mod values;

use values::{
    gemini_logprob, media_kind, media_metadata, mime_of, provider_tool, safety_ratings,
    stream_error, uri_only, usage_of_with,
};

/// Maps the vendor `SSE` stream into core stream events.
pub(crate) fn map(
    sse: SseStream,
    continuity: GeminiContinuity,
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
struct Decoder {
    continuity: GeminiContinuity,
    next_index: u32,
    text_index: Option<u32>,
    reasoning_index: Option<u32>,
    text: String,
    reasoning: String,
    saw_tool_call: bool,
    finished: bool,
    pending_finish: Option<FinishReason>,
    /// The most recent `executableCode` call, so the matching
    /// `codeExecutionResult` correlates with it.
    code_call: Option<CallId>,
    /// The counters this wire spells its own way, if it declares any.
    usage_aliases: Option<BTreeMap<String, String>>,
}

impl Decoder {
    fn new(continuity: GeminiContinuity, quirks: &norte_http::Quirks) -> Self {
        let usage_aliases = quirks.iter().find_map(|quirk| match quirk {
            norte_http::Quirk::UsageFieldAliases { fields } => Some(fields.clone()),
            _ => None,
        });
        Self {
            continuity,
            next_index: 0,
            text_index: None,
            reasoning_index: None,
            text: String::new(),
            reasoning: String::new(),
            saw_tool_call: false,
            finished: false,
            pending_finish: None,
            code_call: None,
            usage_aliases,
        }
    }

    fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        if data == "[DONE]" {
            return Ok(Vec::new());
        }
        let value: Value = serde_json::from_str(data)?;
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
            return Err(stream_error(error));
        }
        let mut events = Vec::new();
        let model = value
            .get("modelVersion")
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty());
        let response_id = value
            .get("responseId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty());
        if model.is_some() || response_id.is_some() {
            events.push(StreamEvent::ResponseMetadata {
                http_status: None,
                retry_count: None,
                resolved_model: model.map(ToOwned::to_owned),
                provider_request_id: None,
                provider_response_id: response_id.map(ToOwned::to_owned),
            });
        }
        self.prompt_feedback(&value);
        self.candidates(&value, &mut events)?;
        if let Some(usage) = value.get("usageMetadata").filter(|usage| !usage.is_null()) {
            events.push(StreamEvent::Usage(usage_of_with(
                usage,
                self.usage_aliases.as_ref(),
            )));
        }
        if let Some(reason) = self.pending_finish.take() {
            events.push(StreamEvent::Finish(reason));
        }
        Ok(events)
    }

    fn prompt_feedback(&mut self, value: &Value) {
        let blocked = value
            .get("promptFeedback")
            .and_then(|feedback| opt_str(feedback, "blockReason"))
            .is_some_and(|reason| !reason.is_empty() && reason != "BLOCK_REASON_UNSPECIFIED");
        if blocked && !self.finished {
            self.finished = true;
            self.pending_finish = Some(FinishReason::ContentFilter);
        }
    }

    fn candidates(&mut self, value: &Value, events: &mut Vec<StreamEvent>) -> Result<()> {
        let candidates = value
            .get("candidates")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for candidate in candidates {
            if let Some(parts) = candidate
                .get("content")
                .and_then(|content| content.get("parts"))
                .and_then(Value::as_array)
            {
                for part in parts {
                    self.part(part, events)?;
                }
            }
            if let Some(reason) = opt_str(&candidate, "finishReason") {
                if !matches!(reason, "" | "FINISH_REASON_UNSPECIFIED") && !self.finished {
                    self.finished = true;
                    self.pending_finish = Some(self.finish_reason(reason));
                }
            }
            self.grounding(&candidate, events);
            self.citation_metadata(&candidate, events);
            safety_ratings(&candidate, events);
            self.logprobs(&candidate, events);
        }
        Ok(())
    }

    /// Surfaces the candidate's per-token probabilities on the text part being
    /// streamed (FR-LP-3). Informational: the accumulator drops the event, so
    /// nothing here reaches the committed message. The vendor's own aggregates
    /// (`logProbabilitySum` on the result, `avgLogprobs` on the candidate) are
    /// not repeated: they are the sum and the mean of the entries surfaced here.
    fn logprobs(&self, candidate: &Value, events: &mut Vec<StreamEvent>) {
        let Some(index) = self.text_index else {
            return;
        };
        let Some(result) = candidate.get("logprobsResult") else {
            return;
        };
        let chosen = result.get("chosenCandidates").and_then(Value::as_array);
        let top = result.get("topCandidates").and_then(Value::as_array);
        let entries: Vec<TokenLogprob> = chosen
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(position, chosen)| {
                gemini_logprob(chosen, top.and_then(|top| top.get(position)))
            })
            .collect();
        if !entries.is_empty() {
            events.push(StreamEvent::Logprobs { index, entries });
        }
    }

    /// Surfaces search / maps grounding as neutral `URL` citations on the text
    /// part being streamed, from both `groundingMetadata.groundingChunks` and a
    /// candidate's `groundingAttributions`.
    fn grounding(&self, candidate: &Value, events: &mut Vec<StreamEvent>) {
        let Some(index) = self.text_index else {
            return;
        };
        let chunks = candidate
            .get("groundingMetadata")
            .and_then(|metadata| metadata.get("groundingChunks"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        let attributed = candidate
            .get("groundingAttributions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|attribution| attribution.get("sourceId"))
            .filter_map(|source| source.get("groundingChunk"));
        let mut seen = std::collections::BTreeSet::new();
        for chunk in chunks.chain(attributed) {
            let context = ["web", "retrievedContext", "maps"]
                .iter()
                .find_map(|key| chunk.get(*key));
            let Some(context) = context else {
                continue;
            };
            let Some(uri) = opt_str(context, "uri") else {
                continue;
            };
            if !seen.insert(uri.to_owned()) {
                continue;
            }
            events.push(StreamEvent::Citation {
                index,
                citation: Citation {
                    source: CitationSource::Url(uri.to_owned()),
                    title: opt_str(context, "title").map(ToOwned::to_owned),
                },
            });
        }
    }

    /// Surfaces `citationMetadata` sources as neutral citations on the text part
    /// being streamed. A source carrying only a URI maps onto a `URL` citation;
    /// one with ranges or licensing keeps its vendor object, so nothing is lost.
    fn citation_metadata(&self, candidate: &Value, events: &mut Vec<StreamEvent>) {
        let Some(index) = self.text_index else {
            return;
        };
        let Some(metadata) = candidate
            .get("citationMetadata")
            .filter(|value| !value.is_null())
        else {
            return;
        };
        let Some(sources) = metadata
            .get("citationSources")
            .or_else(|| metadata.get("citations"))
            .and_then(Value::as_array)
        else {
            return;
        };
        let mut seen = std::collections::BTreeSet::new();
        for source in sources {
            if !seen.insert(source.to_string()) {
                continue;
            }
            let title = opt_str(source, "title").map(ToOwned::to_owned);
            let citation = match uri_only(source) {
                Some(uri) => Citation {
                    source: CitationSource::Url(uri.to_owned()),
                    title,
                },
                None => Citation {
                    source: CitationSource::Extension {
                        namespace: "google".to_owned(),
                        data: source.clone(),
                    },
                    title,
                },
            };
            events.push(StreamEvent::Citation { index, citation });
        }
    }

    fn part(&mut self, part: &Value, events: &mut Vec<StreamEvent>) -> Result<()> {
        if let Some(call) = part.get("functionCall").filter(|call| !call.is_null()) {
            return self.function_call(part, call, events);
        }
        if let Some(code) = part.get("executableCode").filter(|code| !code.is_null()) {
            return self.executable_code(part, code, events);
        }
        if let Some(result) = part
            .get("codeExecutionResult")
            .filter(|result| !result.is_null())
        {
            return self.code_execution_result(part, result, events);
        }
        if let Some(data) = part.get("inlineData").filter(|data| !data.is_null()) {
            return self.inline_data(part, data, events);
        }
        if let Some(data) = part.get("fileData").filter(|data| !data.is_null()) {
            return self.file_data(part, data, events);
        }
        if let Some(text) = opt_str(part, "text") {
            let thought = part
                .get("thought")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            return self.text(part, text, thought, events);
        }
        self.extension(part, events);
        Ok(())
    }

    /// A provider-executed `executableCode` block becomes a typed
    /// `ProviderToolCall`, keeping the verbatim part in continuity so replay
    /// stays byte-exact (FR-ADP-3).
    fn executable_code(
        &mut self,
        part: &Value,
        code: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let index = self.alloc();
        let call_id = CallId::new();
        self.code_call = Some(call_id);
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(part)?,
        });
        events.push(StreamEvent::ProviderToolCall {
            index,
            call_id,
            tool: provider_tool(),
            input: code.clone(),
        });
        self.break_text();
        Ok(())
    }

    /// The provider-executed `codeExecutionResult` becomes a typed
    /// `ProviderToolResult`, correlated with the preceding `executableCode`.
    fn code_execution_result(
        &mut self,
        part: &Value,
        result: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let index = self.alloc();
        let call_id = self.code_call.take().unwrap_or_default();
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(part)?,
        });
        events.push(StreamEvent::ProviderToolResult {
            index,
            call_id,
            tool: provider_tool(),
            output: result.clone(),
            citations: Vec::new(),
        });
        self.break_text();
        Ok(())
    }

    /// Captures any part this decoder does not model — including server-side tool
    /// parts — as an opaque `Extension`, so unknown wire blocks round-trip
    /// unchanged (FR-ADP-3).
    fn extension(&mut self, part: &Value, events: &mut Vec<StreamEvent>) {
        if part.as_object().is_none_or(serde_json::Map::is_empty) {
            return;
        }
        let index = self.alloc();
        events.push(StreamEvent::Part {
            index,
            part: Part::Extension(ExtensionPart {
                namespace: "google".to_owned(),
                data: part.clone(),
            }),
        });
        self.break_text();
    }

    fn text(
        &mut self,
        part: &Value,
        text: &str,
        thought: bool,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let signature = opt_str(part, "thoughtSignature");
        if thought {
            let index = self.reasoning_index.unwrap_or_else(|| {
                let index = self.alloc();
                self.reasoning_index = Some(index);
                self.reasoning.clear();
                events.push(StreamEvent::ReasoningStart {
                    index,
                    visibility: ReasoningVisibility::Summary,
                });
                index
            });
            self.reasoning.push_str(text);
            events.push(StreamEvent::ReasoningDelta {
                index,
                text: text.to_owned(),
            });
            if let Some(signature) = signature {
                let wire = json!({
                    "text": self.reasoning,
                    "thought": true,
                    "thoughtSignature": signature,
                });
                events.push(StreamEvent::Continuity {
                    index,
                    fragment: self.continuity.fragment(&wire)?,
                });
            }
        } else {
            let index = self.text_index.unwrap_or_else(|| {
                let index = self.alloc();
                self.text_index = Some(index);
                self.text.clear();
                index
            });
            self.text.push_str(text);
            events.push(StreamEvent::TextDelta {
                index,
                text: text.to_owned(),
            });
            if let Some(signature) = signature {
                let wire = json!({ "text": self.text, "thoughtSignature": signature });
                events.push(StreamEvent::Continuity {
                    index,
                    fragment: self.continuity.fragment(&wire)?,
                });
            }
        }
        Ok(())
    }

    fn function_call(
        &mut self,
        part: &Value,
        call: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let index = self.alloc();
        let call_id = CallId::new();
        let name = opt_str(call, "name").unwrap_or_default().to_owned();
        let arguments = call.get("args").cloned().unwrap_or_else(|| json!({}));
        self.saw_tool_call = true;
        events.push(StreamEvent::ToolCallStart {
            index,
            call_id,
            name,
        });
        events.push(StreamEvent::ToolCallDelta {
            index,
            call_id,
            name: None,
            arguments: arguments.to_string(),
        });
        events.push(StreamEvent::Continuity {
            index,
            fragment: self.continuity.fragment(part)?,
        });
        events.push(StreamEvent::ToolCallDone { index });
        self.break_text();
        Ok(())
    }

    fn inline_data(
        &mut self,
        part: &Value,
        data: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let bytes = base64_decode(opt_str(data, "data").unwrap_or_default())?;
        let mime = mime_of(data)?;
        let index = self.alloc();
        events.push(StreamEvent::MediaStart {
            index,
            kind: media_kind(mime.as_str()),
            mime,
            metadata: media_metadata(part),
        });
        events.push(StreamEvent::MediaChunk {
            index,
            bytes,
            last: true,
        });
        self.break_text();
        Ok(())
    }

    fn file_data(
        &mut self,
        part: &Value,
        data: &Value,
        events: &mut Vec<StreamEvent>,
    ) -> Result<()> {
        let uri = opt_str(data, "fileUri").unwrap_or_default().to_owned();
        let mime = mime_of(data)?;
        let index = self.alloc();
        let mut media = MediaPart::new(media_kind(mime.as_str()), MediaSource::Url(uri), mime);
        media.metadata = media_metadata(part);
        events.push(StreamEvent::Part {
            index,
            part: Part::Media(media),
        });
        self.break_text();
        Ok(())
    }

    fn alloc(&mut self) -> u32 {
        let index = self.next_index;
        self.next_index = self.next_index.saturating_add(1);
        index
    }

    /// Closes any in-flight text or reasoning part so the next content starts a
    /// distinct part, matching the vendor's part ordering.
    fn break_text(&mut self) {
        self.text_index = None;
        self.text.clear();
        self.reasoning_index = None;
        self.reasoning.clear();
    }

    fn finish_reason(&self, reason: &str) -> FinishReason {
        if self.saw_tool_call {
            return FinishReason::ToolCalls;
        }
        match reason {
            "STOP" => FinishReason::Stop,
            "MAX_TOKENS" => FinishReason::Length,
            "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" | "LANGUAGE"
            | "IMAGE_SAFETY" => FinishReason::ContentFilter,
            other => FinishReason::Other(other.to_owned()),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/generate/stream/tests.rs"]
mod tests;
