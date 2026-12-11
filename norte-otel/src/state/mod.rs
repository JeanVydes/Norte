//! What one operation observes: bounded, and never its content.
//!
//! The state is what a span and its metrics are built from at the end: the
//! firsts, the last usage snapshot, the finish reasons and the outcome. It holds
//! no text, no tool arguments and no continuity payload, so nothing here grows
//! with the content a stream carries.
//!
//! Its memory is bounded by count, not by bytes, and independent of the number
//! of stream deltas: the firsts are one value each, one usage snapshot is kept,
//! and the finish reasons are capped. What is not a byte bound is what the
//! source contract makes finite: one `Usage`, one resolved model, one request
//! id and one response id per operation, each a string the provider chose.
//! How large those values can be is the producer's guarantee, not this crate's:
//! a stream decoded by Norte's HTTP framing is bounded by its 8 MiB frame
//! limit, but any `Model` may produce `StreamEvent`s directly, without passing
//! through it, and its own limits are what apply then. `Usage` is a snapshot:
//! the neutral contract says a usage event is the provider's whole count so
//! far, not an increment, so the last one wins and a stream that said
//! `1000/50`, `1000/100`, `1000/150` reports `1000/150`, never `3000/300`.
//!
//! The clock starts where the operation starts, not where the stream is handed
//! back, so the time a provider spends before its first byte is measured. Once
//! the operation is finalized, its duration stops changing.

use std::time::Duration;

use norte_core::{StreamEvent, Usage};
use web_time::Instant;

mod chunk;
mod debug;

use chunk::{is_chunk, reason_name};

/// The most finish reasons kept: one per generation a response may carry.
///
/// The convention expects one entry per returned choice, so a response with
/// more generations than this is beyond what Norte's contract describes; the
/// count is capped rather than the list growing without end.
const MAX_FINISH_REASONS: usize = 8;

/// How an operation ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The stream ended after its finish, on its own.
    Completed,
    /// The stream ended with an error.
    Failed(String),
    /// The stream was dropped before it ended.
    Abandoned,
    /// The opening call failed, before a stream existed.
    OpenFailed(String),
    /// The opening call was dropped before it answered.
    OpenCancelled,
}

impl Outcome {
    /// The `error.type` value of a failed operation, or `None` for a
    /// successful or unfinished one.
    #[must_use]
    pub fn error_type(&self) -> Option<&str> {
        match self {
            Self::Failed(kind) | Self::OpenFailed(kind) => Some(kind),
            Self::Completed | Self::Abandoned | Self::OpenCancelled => None,
        }
    }

    /// The outcome as the bounded attribute value metrics are labelled with.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed(_) => "failed",
            Self::Abandoned => "abandoned",
            Self::OpenFailed(_) => "open_failed",
            Self::OpenCancelled => "open_cancelled",
        }
    }
}

/// What one operation has observed so far.
#[derive(Clone)]
pub struct Observation {
    start: Instant,
    ended_at: Option<Duration>,
    first_event: Option<Duration>,
    first_content: Option<Duration>,
    first_text: Option<Duration>,
    first_refusal: Option<Duration>,
    first_reasoning: Option<Duration>,
    last_content: Option<Duration>,
    last_chunk: Option<Instant>,
    last_gap: Option<Duration>,
    max_gap: Option<Duration>,
    event_count: u64,
    chunk_count: u64,
    text_chunks: u64,
    reasoning_chunks: u64,
    usage: Option<Usage>,
    finish_reasons: Vec<String>,
    resolved_model: Option<String>,
    request_id: Option<String>,
    response_id: Option<String>,
    http_status: Option<u16>,
    retry_count: Option<u32>,
    tool_calls: u64,
    outcome: Option<Outcome>,
    body_bytes: u64,
    body_chunks: u64,
    first_body_chunk: Option<Duration>,
}

impl Default for Observation {
    fn default() -> Self {
        Self::start()
    }
}

impl Observation {
    /// An observation whose clock starts now.
    #[must_use]
    pub fn start() -> Self {
        Self::since(Instant::now())
    }

    /// An observation sharing an operation's origin.
    ///
    /// A second observer of one operation (the HTTP body after its headers,
    /// for instance) passes the instant the operation started, so every
    /// duration it reports is measured from the same origin.
    #[must_use]
    pub fn since(start: Instant) -> Self {
        Self {
            start,
            ended_at: None,
            first_event: None,
            first_content: None,
            first_text: None,
            first_refusal: None,
            first_reasoning: None,
            last_content: None,
            last_chunk: None,
            last_gap: None,
            max_gap: None,
            event_count: 0,
            chunk_count: 0,
            text_chunks: 0,
            reasoning_chunks: 0,
            usage: None,
            finish_reasons: Vec::new(),
            resolved_model: None,
            request_id: None,
            response_id: None,
            http_status: None,
            retry_count: None,
            tool_calls: 0,
            outcome: None,
            body_bytes: 0,
            body_chunks: 0,
            first_body_chunk: None,
        }
    }

    /// How long the operation ran: up to its finalization once it ended, and up
    /// to now while it is still running.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.ended_at.unwrap_or_else(|| self.start.elapsed())
    }

    /// Observes one event, keeping the firsts and the last of each kind.
    pub fn event(&mut self, event: &StreamEvent) {
        let now = Instant::now();
        let at = now.duration_since(self.start);
        self.event_count = self.event_count.saturating_add(1);
        self.first_event.get_or_insert(at);
        self.last_gap = None;
        if is_chunk(event) {
            self.chunk_count = match self.last_chunk {
                Some(last) => {
                    let gap = now.duration_since(last);
                    self.last_gap = Some(gap);
                    self.max_gap = Some(self.max_gap.map_or(gap, |max| max.max(gap)));
                    self.chunk_count.saturating_add(1)
                }
                None => 1,
            };
            self.last_chunk = Some(now);
            self.first_content.get_or_insert(at);
            self.last_content = Some(at);
        }
        match event {
            // A delta with no text is not visible content: the event arrived,
            // but nothing a reader would see did.
            StreamEvent::TextDelta { text, .. } if !text.is_empty() => {
                self.first_text.get_or_insert(at);
                self.text_chunks = self.text_chunks.saturating_add(1);
            }
            StreamEvent::RefusalDelta { text, .. } if !text.is_empty() => {
                self.first_refusal.get_or_insert(at);
            }
            StreamEvent::ReasoningDelta { text, .. } if !text.is_empty() => {
                self.first_reasoning.get_or_insert(at);
                self.reasoning_chunks = self.reasoning_chunks.saturating_add(1);
            }
            StreamEvent::ToolCallStart { .. } => {
                self.tool_calls = self.tool_calls.saturating_add(1);
            }
            // A snapshot, not an increment: the last one is the whole count.
            StreamEvent::Usage(usage) => self.usage = Some(usage.clone()),
            StreamEvent::Finish(reason) => self.keep_finish_reason(reason_name(reason)),
            StreamEvent::ResponseMetadata {
                http_status,
                retry_count,
                resolved_model,
                provider_request_id,
                provider_response_id,
                provider_conversation_id: _,
            } => {
                self.http_status = http_status.or(self.http_status);
                self.retry_count = retry_count.or(self.retry_count);
                if let Some(model) = resolved_model {
                    self.resolved_model = Some(model.clone());
                }
                if let Some(id) = provider_request_id {
                    self.request_id = Some(id.clone());
                }
                if let Some(id) = provider_response_id {
                    self.response_id = Some(id.clone());
                }
            }
            _ => {}
        }
    }

    /// Keeps one finish reason, without growing past [`MAX_FINISH_REASONS`].
    ///
    /// Repeats are kept: the convention aligns one entry with each generation,
    /// and two generations may legitimately end for the same reason. Only the
    /// count is bounded.
    fn keep_finish_reason(&mut self, reason: String) {
        if self.finish_reasons.len() < MAX_FINISH_REASONS {
            self.finish_reasons.push(reason);
        }
    }

    /// Records how the operation ended, if it has not been recorded yet, and
    /// freezes the duration.
    ///
    /// This is for an operation that is over: an opening that failed or was
    /// cancelled, a stream that ended or was dropped. The first outcome wins,
    /// and the duration is frozen with it, so a finalized observation read much
    /// later reports the same duration.
    pub fn finish(&mut self, outcome: Outcome) {
        if self.outcome.is_none() {
            self.outcome = Some(outcome);
        }
        self.finalize();
    }

    /// Records a failure the stream yielded, without freezing the duration.
    ///
    /// A stream may keep yielding after an error, and the wrapper stays
    /// transparent, so the operation is still running: its duration must cover
    /// what comes after the error too. The first outcome wins; the clock is
    /// stopped by [`Self::finalize`], at the end of the stream or its drop.
    pub fn mark_failed(&mut self, kind: String) {
        if self.outcome.is_none() {
            self.outcome = Some(Outcome::Failed(kind));
        }
    }

    /// Stops the clock, if it is still running.
    pub fn finalize(&mut self) {
        if self.ended_at.is_none() {
            self.ended_at = Some(self.start.elapsed());
        }
    }
}

mod reads;
