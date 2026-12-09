//! What one operation observes, in constant size.
//!
//! The state is what a span and its metrics are built from at the end: the
//! first timings, the last usage snapshot, the finish reasons and the outcome.
//! It holds no text, no tool arguments and no continuity payload, so its size
//! does not depend on the stream it observes: a long answer and a short one
//! cost the same, and there is nothing to bound because nothing grows.
//!
//! Usage is the one value that repeats. The neutral contract says a `Usage`
//! event is the provider's whole count so far (a snapshot), not an increment,
//! so the last one wins: summing them would report a stream that said
//! `1000/50`, `1000/100`, `1000/150` as `3000/300`.

use std::time::Duration;

use norte_core::{StreamEvent, Usage};
use web_time::Instant;

mod chunk;

use chunk::{is_chunk, reason_name};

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
}

impl Outcome {
    /// The `error.type` value of a failed operation, or `None` for a
    /// successful or unfinished one.
    #[must_use]
    pub fn error_type(&self) -> Option<&str> {
        match self {
            Self::Failed(kind) | Self::OpenFailed(kind) => Some(kind),
            Self::Completed | Self::Abandoned => None,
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
        }
    }
}

/// What one operation has observed so far.
#[derive(Clone, Debug)]
pub struct Observation {
    start: Instant,
    first_event: Option<Duration>,
    first_content: Option<Duration>,
    first_text: Option<Duration>,
    first_reasoning: Option<Duration>,
    last_chunk: Option<Instant>,
    last_gap: Option<Duration>,
    event_count: u64,
    chunk_count: u64,
    max_gap: Duration,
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
    /// An observation that started now.
    #[must_use]
    pub fn start() -> Self {
        Self {
            start: Instant::now(),
            first_event: None,
            first_content: None,
            first_text: None,
            first_reasoning: None,
            last_chunk: None,
            last_gap: None,
            event_count: 0,
            chunk_count: 0,
            max_gap: Duration::ZERO,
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

    /// How long the operation has run.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    /// Observes one event, keeping the firsts and the last of each kind.
    pub fn event(&mut self, event: &StreamEvent) {
        let now = Instant::now();
        let at = now.duration_since(self.start);
        self.event_count = self.event_count.saturating_add(1);
        self.first_event.get_or_insert(at);
        self.last_gap = None;
        if is_chunk(event) {
            if let Some(last) = self.last_chunk {
                let gap = now.duration_since(last);
                self.last_gap = Some(gap);
                self.max_gap = self.max_gap.max(gap);
                self.chunk_count = self.chunk_count.saturating_add(1);
            } else {
                self.chunk_count = 1;
            }
            self.last_chunk = Some(now);
            self.first_content.get_or_insert(at);
        }
        match event {
            StreamEvent::TextDelta { .. } => {
                self.first_text.get_or_insert(at);
            }
            StreamEvent::ReasoningDelta { .. } => {
                self.first_reasoning.get_or_insert(at);
            }
            StreamEvent::ToolCallStart { .. } => {
                self.tool_calls = self.tool_calls.saturating_add(1);
            }
            // A snapshot, not an increment: the last one is the whole count.
            StreamEvent::Usage(usage) => self.usage = Some(usage.clone()),
            StreamEvent::Finish(reason) => self.finish_reasons.push(reason_name(reason)),
            StreamEvent::ResponseMetadata {
                http_status,
                retry_count,
                resolved_model,
                provider_request_id,
                provider_response_id,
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

    /// Observes one chunk of an HTTP body: its length, and when the first
    /// non-empty one arrived.
    pub fn bytes(&mut self, length: usize) {
        self.body_chunks = self.body_chunks.saturating_add(1);
        self.body_bytes = self
            .body_bytes
            .saturating_add(u64::try_from(length).unwrap_or(u64::MAX));
        if length > 0 {
            self.first_body_chunk.get_or_insert(self.start.elapsed());
        }
    }

    /// The bytes of body observed so far.
    #[must_use]
    pub fn body_bytes(&self) -> u64 {
        self.body_bytes
    }

    /// How many body chunks arrived, empty ones included.
    #[must_use]
    pub fn body_chunks(&self) -> u64 {
        self.body_chunks
    }

    /// Time to the first non-empty body chunk, when one arrived.
    #[must_use]
    pub fn first_body_chunk(&self) -> Option<Duration> {
        self.first_body_chunk
    }

    /// Records how the operation ended, if it has not been recorded yet.
    pub fn finish(&mut self, outcome: Outcome) {
        if self.outcome.is_none() {
            self.outcome = Some(outcome);
        }
    }

    /// The outcome, or `Abandoned` when the stream was dropped unfinished.
    #[must_use]
    pub fn outcome(&self) -> Outcome {
        self.outcome.clone().unwrap_or(Outcome::Abandoned)
    }

    /// Time to the first chunk, when a chunk arrived.
    #[must_use]
    pub fn first_content(&self) -> Option<Duration> {
        self.first_content
    }

    /// The final usage snapshot, when the provider reported one.
    #[must_use]
    pub fn usage(&self) -> Option<&Usage> {
        self.usage.as_ref()
    }

    /// The finish reasons, in the order they arrived.
    #[must_use]
    pub fn finish_reasons(&self) -> &[String] {
        &self.finish_reasons
    }

    /// How many events were observed.
    #[must_use]
    pub fn event_count(&self) -> u64 {
        self.event_count
    }

    /// How many chunks were observed, by the convention's definition.
    #[must_use]
    pub fn chunk_count(&self) -> u64 {
        self.chunk_count
    }

    /// The longest silence between two chunks.
    #[must_use]
    pub fn max_gap(&self) -> Duration {
        self.max_gap
    }

    /// The gap before the chunk just observed, which is what the per-chunk
    /// metric records for it.
    #[must_use]
    pub fn last_gap(&self) -> Option<Duration> {
        self.last_gap
    }

    /// The model the response resolved to, when it said.
    #[must_use]
    pub fn resolved_model(&self) -> Option<&str> {
        self.resolved_model.as_deref()
    }

    /// The provider's request id, when it sent one.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    /// The provider's response id, when it sent one.
    #[must_use]
    pub fn response_id(&self) -> Option<&str> {
        self.response_id.as_deref()
    }

    /// The HTTP status the transport saw, when it saw one.
    #[must_use]
    pub fn http_status(&self) -> Option<u16> {
        self.http_status
    }

    /// The retries the transport performed, when it reported them.
    #[must_use]
    pub fn retry_count(&self) -> Option<u32> {
        self.retry_count
    }

    /// How many tool calls started.
    #[must_use]
    pub fn tool_calls(&self) -> u64 {
        self.tool_calls
    }

    /// Time to the first event of any kind.
    #[must_use]
    pub fn first_event(&self) -> Option<Duration> {
        self.first_event
    }

    /// Time to the first visible text.
    #[must_use]
    pub fn first_text(&self) -> Option<Duration> {
        self.first_text
    }

    /// Time to the first reasoning.
    #[must_use]
    pub fn first_reasoning(&self) -> Option<Duration> {
        self.first_reasoning
    }
}
