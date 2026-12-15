//! Folding stream events into message parts, bounded by the stream limits.
//!
//! One event at a time: a delta grows the partial at its index, a closing event
//! turns it into a neutral part, and every byte is charged against the budget
//! before it is kept. The parts are in [`partial`], the budget in [`budget`] and
//! the closing in [`assemble`].

use super::budget::check_growth;
use super::{
    BTreeMap, CallId, Citation, Error, FinishReason, MediaKind, MediaMetadata, MediaPart,
    MediaSource, MimeType, Part, ProviderToolCallPart, ProviderToolResultPart, ReasoningPart,
    ReasoningVisibility, RefusalPart, Result, StreamEvent, StreamLimits, TextPart, ToolCallPart,
    ToolName, Usage,
};

mod assemble;
mod budget;
mod grow;
mod partial;
mod parts;

use partial::{MediaChunkEnd, Partial};
use parts::RetainedContinuity;

/// The result of folding a whole stream: the parts, the finish reason and the
/// usage the provider reported.
#[derive(Clone, Debug, Default)]
pub struct Accumulated {
    /// The parts, in index order.
    pub parts: Vec<Part>,
    /// Why the provider stopped generating.
    pub finish_reason: Option<FinishReason>,
    /// The usage the provider reported.
    pub usage: Usage,
}

/// Reassembles a stream into message parts under a fixed memory budget.
///
/// Partial content never reaches the store: the engine forwards completed
/// parts as they close and keeps only the in-flight buffer here.
#[derive(Clone, Debug)]
pub struct StreamAccumulator {
    limits: StreamLimits,
    partials: BTreeMap<u32, Partial>,
    complete: BTreeMap<u32, Part>,
    continuity: BTreeMap<u32, RetainedContinuity>,
    finish_reason: Option<FinishReason>,
    usage: Usage,
    /// Whether [`StreamEvent::Finish`] has been seen: after it only usage and
    /// metadata are accepted.
    finished: bool,
    /// Bytes held across every part and continuity token so far, which is what
    /// the total budget bounds.
    held: usize,
}

impl StreamAccumulator {
    /// An accumulator bounded by the given stream limits.
    #[must_use]
    pub fn new(limits: StreamLimits) -> Self {
        Self {
            limits,
            partials: BTreeMap::new(),
            complete: BTreeMap::new(),
            continuity: BTreeMap::new(),
            finish_reason: None,
            usage: Usage::default(),
            finished: false,
            held: 0,
        }
    }

    /// Applies one event, returning the part it completed, if any.
    ///
    /// # Errors
    ///
    /// Returns a codec error for an event that does not suit the part it targets,
    /// restarts an open part or overwrites a closed part, and
    /// [`Error::LimitExceeded`] once a partial part exceeds its byte budget.
    /// The event is refused when it carries content after a [`StreamEvent::Finish`]:
    /// usage and metadata may still arrive, but a text delta or a new tool call
    /// after the end is a broken stream, not content.
    pub fn apply(&mut self, event: StreamEvent) -> Result<Option<Part>> {
        self.check_index(&event)?;
        self.check_not_finished(&event)?;
        self.dispatch(event)
    }

    /// Refuses an event that carries content after the end of the stream.
    ///
    /// Usage and metadata may still arrive after [`StreamEvent::Finish`], but a
    /// text delta or a new tool call after it is a broken stream, not content.
    fn check_not_finished(&self, event: &StreamEvent) -> Result<()> {
        if self.finished && carries_content(event) {
            return Err(Error::Codec(
                "content after the stream's Finish event".to_owned(),
            ));
        }
        Ok(())
    }

    /// Routes one event to the part it targets, keeping the disjoint operations
    /// (text, reasoning, tools, media) in one visible table.
    #[allow(
        clippy::too_many_lines,
        reason = "one match over every event is clearer than a split that hides the table"
    )]
    fn dispatch(&mut self, event: StreamEvent) -> Result<Option<Part>> {
        match event {
            StreamEvent::TextStart { index } => self.begin(
                index,
                Partial::Text {
                    text: String::new(),
                    citations: Vec::new(),
                },
            ),
            StreamEvent::TextDelta { index, text } => self.grow_text(index, &text),
            StreamEvent::ReasoningStart { index, visibility } => self.begin(
                index,
                Partial::Reasoning {
                    visibility,
                    text: String::new(),
                },
            ),
            StreamEvent::ReasoningDelta { index, text } => self.grow_reasoning(index, &text),
            StreamEvent::RefusalDelta { index, text } => self.grow_refusal(index, &text),
            StreamEvent::ToolCallStart {
                index,
                call_id,
                name,
            } => self.begin_tool_call(index, call_id, name),
            StreamEvent::ToolCallDelta {
                index,
                call_id,
                name,
                arguments,
            } => self.grow_tool_call(index, call_id, name, &arguments),
            StreamEvent::ToolCallDone { index } => self.close_tool_call(index),
            StreamEvent::MediaStart {
                index,
                kind,
                mime,
                metadata,
            } => self.begin(
                index,
                Partial::Media {
                    kind,
                    mime,
                    metadata,
                    bytes: Vec::new(),
                },
            ),
            StreamEvent::MediaChunk { index, bytes, last } => self.grow_media(
                index,
                &bytes,
                if last {
                    MediaChunkEnd::Last
                } else {
                    MediaChunkEnd::More
                },
            ),
            StreamEvent::MediaMetadata { index, metadata } => {
                self.set_media_metadata(index, metadata)
            }
            StreamEvent::ProviderToolCall {
                index,
                call_id,
                tool,
                input,
            } => self
                .complete(
                    index,
                    Part::ProviderToolCall(ProviderToolCallPart {
                        call_id,
                        tool,
                        input,
                        continuity: None,
                    }),
                )
                .map(Some),
            StreamEvent::ProviderToolResult {
                index,
                call_id,
                tool,
                output,
                citations,
            } => self
                .complete(
                    index,
                    Part::ProviderToolResult(ProviderToolResultPart {
                        call_id,
                        tool,
                        output,
                        citations,
                        continuity: None,
                    }),
                )
                .map(Some),
            StreamEvent::Citation { index, citation } => self.add_citation(index, citation),
            StreamEvent::Part { index, part } => self.complete(index, part).map(Some),
            StreamEvent::Continuity { .. }
            | StreamEvent::SafetyRatings { .. }
            | StreamEvent::Logprobs { .. }
            | StreamEvent::ResponseMetadata { .. } => Ok(None),
            StreamEvent::Usage(usage) => Ok(self.set_usage(usage)),
            StreamEvent::Finish(reason) => {
                self.finished = true;
                self.finish_reason = Some(reason);
                Ok(None)
            }
        }
    }

    fn check_index(&self, event: &StreamEvent) -> Result<()> {
        match event {
            StreamEvent::TextStart { index }
            | StreamEvent::TextDelta { index, .. }
            | StreamEvent::ReasoningStart { index, .. }
            | StreamEvent::ReasoningDelta { index, .. }
            | StreamEvent::RefusalDelta { index, .. }
            | StreamEvent::ToolCallStart { index, .. }
            | StreamEvent::ToolCallDelta { index, .. }
            | StreamEvent::MediaStart { index, .. }
            | StreamEvent::MediaChunk { index, .. }
            | StreamEvent::MediaMetadata { index, .. }
            | StreamEvent::ProviderToolCall { index, .. }
            | StreamEvent::ProviderToolResult { index, .. }
            | StreamEvent::Citation { index, .. }
            | StreamEvent::Part { index, .. }
                if self.complete.contains_key(index) =>
            {
                Err(Error::Codec(format!(
                    "event for a closed part at index {index}"
                )))
            }
            _ => Ok(()),
        }
    }

    /// Keeps the usage the provider reported, which is the last one it sent.
    fn set_usage(&mut self, usage: Usage) -> Option<Part> {
        self.usage = usage;
        None
    }
}

/// Whether an event adds content to the answer, as opposed to closing it or
/// describing it.
///
/// Usage, metadata, continuity and safety ratings may follow a `Finish`; a
/// text delta or a new tool call may not.
fn carries_content(event: &StreamEvent) -> bool {
    match event {
        StreamEvent::TextStart { .. }
        | StreamEvent::TextDelta { .. }
        | StreamEvent::ReasoningStart { .. }
        | StreamEvent::ReasoningDelta { .. }
        | StreamEvent::RefusalDelta { .. }
        | StreamEvent::ToolCallStart { .. }
        | StreamEvent::ToolCallDelta { .. }
        | StreamEvent::ToolCallDone { .. }
        | StreamEvent::MediaStart { .. }
        | StreamEvent::MediaChunk { .. }
        | StreamEvent::ProviderToolCall { .. }
        | StreamEvent::ProviderToolResult { .. }
        | StreamEvent::Part { .. } => true,
        StreamEvent::MediaMetadata { .. }
        | StreamEvent::Citation { .. }
        | StreamEvent::Continuity { .. }
        | StreamEvent::SafetyRatings { .. }
        | StreamEvent::Logprobs { .. }
        | StreamEvent::ResponseMetadata { .. }
        | StreamEvent::Usage(_)
        | StreamEvent::Finish(_) => false,
    }
}
