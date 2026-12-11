//! The SSE decoder of the `generateContent` wire: it turns each vendor chunk
//! into core stream events.

use std::collections::BTreeMap;

use norte_core::{FinishReason, ModelStream, Result, StreamEvent, TokenLogprob};
use norte_http::{SseStream, decode_model_stream};
#[cfg(test)]
use serde_json::Value;

use crate::continuity::GeminiContinuity;

mod citations;
mod parts;
mod values;

use super::output::{Candidate, Generated};
use values::{gemini_logprob, safety_ratings, stream_error};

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
pub(super) struct Decoder {
    continuity: GeminiContinuity,
    next_index: u32,
    text_index: Option<u32>,
    /// Last visible text anchor and its native candidate. A subsequent tool/media
    /// part closes the text cursor, but cannot become the source of text citations.
    candidate_text: Option<(u32, u32)>,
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
    pub(super) fn new(continuity: GeminiContinuity, quirks: &norte_http::Quirks) -> Self {
        let usage_aliases = quirks.iter().find_map(|quirk| match quirk {
            norte_http::Quirk::UsageFieldAliases { fields } => Some(fields.clone()),
            _ => None,
        });
        Self {
            continuity,
            next_index: 0,
            text_index: None,
            candidate_text: None,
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
        #[derive(serde::Deserialize)]
        struct Chunk {
            error: Option<values::RpcError>,
            #[serde(flatten)]
            generated: Generated,
        }
        if data == "[DONE]" {
            return Ok(Vec::new());
        }
        let Chunk { error, generated } = serde_json::from_str(data)?;
        if let Some(error) = error {
            return Err(stream_error(error));
        }
        self.generated(generated)
    }

    pub(super) fn generated(&mut self, generated: Generated) -> Result<Vec<StreamEvent>> {
        let mut events = Vec::new();
        let model = generated.model_version.filter(|s| !s.is_empty());
        let response_id = generated.response_id.filter(|s| !s.is_empty());
        if model.is_some() || response_id.is_some() {
            events.push(StreamEvent::ResponseMetadata {
                http_status: None,
                retry_count: None,
                resolved_model: model,
                provider_request_id: None,
                provider_response_id: response_id,
                provider_conversation_id: None,
            });
        }
        if let Some(feedback) = generated.prompt_feedback {
            if !self.finished
                && feedback
                    .block_reason
                    .as_deref()
                    .is_some_and(|s| !matches!(s, "" | "BLOCK_REASON_UNSPECIFIED"))
            {
                self.finished = true;
                self.pending_finish = Some(FinishReason::ContentFilter);
            }
        }
        for candidate in generated.candidates {
            self.candidate(&candidate, &mut events)?;
        }
        if let Some(usage) = generated.usage_metadata {
            events.push(StreamEvent::Usage(
                usage.into_usage(self.usage_aliases.as_ref())?,
            ));
        }
        if let Some(reason) = self.pending_finish.take() {
            events.push(StreamEvent::Finish(reason));
        }
        Ok(events)
    }

    fn candidate(&mut self, candidate: &Candidate, events: &mut Vec<StreamEvent>) -> Result<()> {
        let native_index = candidate.index.unwrap_or(0);
        if let Some(content) = &candidate.content {
            for part in &content.parts {
                self.part(part, events)?;
                if part.text.is_some() && !part.thought.unwrap_or(false) {
                    self.candidate_text = self.text_index.map(|index| (native_index, index));
                }
            }
        }
        if let Some(reason) = candidate.finish_reason.as_deref() {
            if !matches!(reason, "" | "FINISH_REASON_UNSPECIFIED") && !self.finished {
                self.finished = true;
                self.pending_finish = Some(self.finish_reason(reason));
            }
        }
        let anchor = self
            .candidate_text
            .filter(|(owner, _)| *owner == native_index)
            .map(|(_, index)| index);
        if let Some(index) = anchor {
            citations::grounding(index, candidate, events);
            citations::citation_metadata(index, candidate, events)?;
        }
        safety_ratings(&candidate.safety_ratings, events);
        if let Some(index) = anchor {
            Self::logprobs(index, candidate, events);
        }
        Ok(())
    }

    /// Surfaces the candidate's per-token probabilities on the text part being
    /// streamed (FR-LP-3). Informational: the accumulator drops the event, so
    /// nothing here reaches the committed message. The vendor's own aggregates
    /// (`logProbabilitySum` on the result, `avgLogprobs` on the candidate) are
    /// not repeated: they are the sum and the mean of the entries surfaced here.
    fn logprobs(index: u32, candidate: &Candidate, events: &mut Vec<StreamEvent>) {
        let Some(result) = &candidate.logprobs_result else {
            return;
        };
        let entries: Vec<TokenLogprob> = result
            .chosen_candidates
            .iter()
            .enumerate()
            .filter_map(|(position, chosen)| {
                gemini_logprob(chosen, result.top_candidates.get(position))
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
