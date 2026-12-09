//! The SSE decoder of the `generateContent` wire: it turns each vendor chunk
//! into core stream events.

use std::collections::BTreeMap;

use norte_core::{FinishReason, ModelStream, Result, StreamEvent, TokenLogprob};
use norte_http::{SseStream, decode_model_stream};
use serde_json::Value;

use crate::continuity::GeminiContinuity;

mod citations;
mod parts;
mod values;

use values::{gemini_logprob, safety_ratings, stream_error, usage_of_with};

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
    code_call: Option<norte_core::CallId>,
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
            .and_then(|feedback| norte_core::wire::opt_str(feedback, "blockReason"))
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
            if let Some(reason) = norte_core::wire::opt_str(&candidate, "finishReason") {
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

/// A stateful entry point the `fuzz` crate drives with arbitrary `SSE` payloads.
///
/// Enabled by the `fuzz` feature. It is not part of the supported API.
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub struct FuzzGenerate {
    decoder: Decoder,
}

#[cfg(feature = "fuzz")]
impl FuzzGenerate {
    /// Creates a decoder bound to `continuity`.
    #[must_use]
    pub fn new(continuity: GeminiContinuity) -> Self {
        Self {
            decoder: Decoder::new(continuity, &norte_http::Quirks::new()),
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
