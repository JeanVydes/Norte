//! The decoder of the `Chat Completions` stream: one vendor chunk in, neutral
//! events out.
//!
//! Each responsibility is its own module beside this one: the reasoning shape
//! ([`reasoning`]), the usage counters ([`usage`]), the tool calls ([`tools`])
//! and the audio output ([`audio`]). This file reads the envelope and calls
//! them.

use norte_core::{ModelStream, ReasoningVisibility, Result, StreamEvent};
use norte_http::{Ending, Quirk, Quirks, SseStream, decode_model_stream};
use serde_json::Value;

use self::chunk::{chat_citation, finish_reason, push_logprobs, stream_error};
use self::ending::{Completion, DONE};
use crate::continuity::OpenAiContinuity;

use self::audio::AudioStream;
use self::reasoning::{Reads, ReasoningReader};
use self::tools::ToolCalls;
use self::usage::UsageReader;

mod audio;
mod chunk;
mod ending;
mod path;
mod reasoning;
mod tools;
mod usage;

const REASONING_INDEX: u32 = 0;
const TEXT_INDEX: u32 = 1;
const REFUSAL_INDEX: u32 = 2;
/// Where opaque reasoning blocks start: past the text, refusal and tool slots,
/// so a block never shares an index with them.
const OPAQUE_BASE: u32 = 10_000;

/// Maps the vendor `SSE` stream into core stream events.
pub(crate) fn map(sse: SseStream, continuity: OpenAiContinuity, quirks: &Quirks) -> ModelStream {
    let termination = quirks.iter().find_map(|quirk| match quirk {
        Quirk::StreamTermination(termination) => Some(*termination),
        _ => None,
    });
    let completion = Completion::new(termination);
    let sse = completion.input(sse);
    let mut decoder = Decoder::new(continuity, quirks, completion);
    decode_model_stream(sse, Ending::from_termination(termination), move |event| {
        decoder.decode(&event.data)
    })
}

#[derive(Clone, Debug)]
struct Decoder {
    completion: Completion,
    continuity: OpenAiContinuity,
    /// Where the vendor keeps opaque material of a tool call, if it keeps any.
    continuity_path: Option<String>,
    reasoning: ReasoningReader,
    /// The reasoning part indices already opened, so each one starts once.
    started: std::collections::BTreeSet<u32>,
    /// The next free index for an opaque reasoning block.
    next_block: u32,
    tools: ToolCalls,
    audio: AudioStream,
    usage: UsageReader,
}

impl Decoder {
    fn new(continuity: OpenAiContinuity, quirks: &Quirks, completion: Completion) -> Self {
        let continuity_path = quirks.iter().find_map(|quirk| match quirk {
            Quirk::ToolCallContinuityField { path } => Some(path.clone()),
            _ => None,
        });
        Self {
            completion,
            reasoning: ReasoningReader::new(quirks),
            tools: ToolCalls::new(quirks.contains(&Quirk::ToolCallIndexOptional)),
            usage: UsageReader::new(quirks),
            continuity,
            continuity_path,
            started: std::collections::BTreeSet::new(),
            next_block: OPAQUE_BASE,
            audio: AudioStream::default(),
        }
    }

    fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        if data == DONE {
            let mut events = Vec::new();
            self.release(&mut events)?;
            events.extend(self.audio.flush());
            self.completion.marker(&mut events);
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
            self.completion.check_choice()?;
            if let Some(delta) = choice.get("delta") {
                self.delta(delta, &mut events)?;
            }
            if let Some(logprobs) = choice.get("logprobs").filter(|value| !value.is_null()) {
                push_logprobs(logprobs, &mut events);
            }
            if let Some(finish) = choice.get("finish_reason").and_then(Value::as_str) {
                self.release(&mut events)?;
                events.extend(self.audio.flush());
                self.completion.reason(finish_reason(finish), &mut events);
            }
        }
        Ok(events)
    }

    /// Writes what a delta yielded: the visible text first, then each reasoning
    /// entry behind its start event, then the opaque blocks as continuity.
    ///
    /// An opaque block opens the reasoning part too: a vendor that sends only
    /// an encrypted block still produced reasoning, and the continuity has to
    /// hang off a part or the accumulator drops it at the end.
    ///
    /// Each block gets a part index of its own. A block is independent material
    /// with its own id and signature, so sharing one index would make each block
    /// overwrite the one before it in the token; one index each is what keeps all
    /// of them, in order.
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
            self.start_reasoning(events, REASONING_INDEX, ReasoningVisibility::Full);
            events.push(StreamEvent::ReasoningDelta {
                index: REASONING_INDEX,
                text,
            });
        }
        for (text, block) in reads.structured_text {
            let index = self.next_block_index();
            self.start_reasoning(events, index, ReasoningVisibility::Full);
            events.push(StreamEvent::ReasoningDelta { index, text });
            events.push(StreamEvent::Continuity {
                index,
                fragment: self.continuity.fragment(&block)?,
            });
        }
        for block in reads.opaque {
            // Encrypted or structured material is not text a reader can see:
            // it is reasoning the vendor redacted, and it says so.
            let index = self.next_block_index();
            self.start_reasoning(events, index, ReasoningVisibility::Redacted);
            events.push(StreamEvent::Continuity {
                index,
                fragment: self.continuity.fragment(&block)?,
            });
        }
        Ok(())
    }

    /// The next free index for an opaque reasoning block: past the text and
    /// tool indices, so a block never shares a slot with either.
    fn next_block_index(&mut self) -> u32 {
        let index = self.next_block;
        self.next_block = self.next_block.saturating_add(1);
        index
    }

    /// Opens a reasoning part once per index, with the visibility its first
    /// content has.
    fn start_reasoning(
        &mut self,
        events: &mut Vec<StreamEvent>,
        index: u32,
        visibility: ReasoningVisibility,
    ) {
        if !self.started.insert(index) {
            return;
        }
        events.push(StreamEvent::ReasoningStart { index, visibility });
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
        let model = norte_core::wire::opt_str(value, "model").filter(|model| !model.is_empty());
        let response_id = norte_core::wire::opt_str(value, "id").filter(|id| !id.is_empty());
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
        if let Some(usage) = value.get("usage").filter(|usage| !usage.is_null()) {
            events.push(StreamEvent::Usage(self.usage.read(usage)));
        }
    }

    fn delta(&mut self, delta: &Value, events: &mut Vec<StreamEvent>) -> Result<()> {
        let reads = self.reasoning.read(delta);
        self.emit(reads, events)?;
        if let Some(text) =
            norte_core::wire::opt_str(delta, "refusal").filter(|text| !text.is_empty())
        {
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
            decoder: Decoder::new(continuity, &Quirks::new(), Completion::new(None)),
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
