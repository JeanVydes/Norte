//! What an observation reports once the stream is over.
//!
//! Every accessor is a read of the bounded state: the timings of the firsts,
//! the final usage snapshot and what the provider said about the response.
//! Nothing here touches the stream.

use std::time::Duration;

use norte_core::Usage;

use super::Observation;

impl Observation {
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

    /// The finish reasons, in the order they arrived, without repeats.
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

    /// How many non-empty text deltas were observed.
    #[must_use]
    pub fn text_chunk_count(&self) -> u64 {
        self.text_chunks
    }

    /// How many non-empty reasoning deltas were observed.
    #[must_use]
    pub fn reasoning_chunk_count(&self) -> u64 {
        self.reasoning_chunks
    }

    /// The longest silence between two chunks, when there were two.
    #[must_use]
    pub fn max_gap(&self) -> Option<Duration> {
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

    /// The outcome, or `Abandoned` when the stream was dropped unfinished.
    #[must_use]
    pub fn outcome(&self) -> super::Outcome {
        self.outcome.clone().unwrap_or(super::Outcome::Abandoned)
    }

    /// Whether an outcome was recorded, which tells a drop after a failure
    /// from a drop of a stream that never ended.
    #[must_use]
    pub fn outcome_recorded(&self) -> bool {
        self.outcome.is_some()
    }

    /// Observes one chunk of an HTTP body: its length, and when the first
    /// non-empty one arrived, measured from the operation's origin.
    pub fn bytes(&mut self, length: usize) {
        self.body_chunks = self.body_chunks.saturating_add(1);
        self.body_bytes = self
            .body_bytes
            .saturating_add(u64::try_from(length).unwrap_or(u64::MAX));
        if length > 0 && self.first_body_chunk.is_none() {
            self.first_body_chunk = Some(self.start.elapsed());
        }
    }

    /// Time to the first non-empty visible text.
    #[must_use]
    pub fn first_text(&self) -> Option<Duration> {
        self.first_text
    }

    /// Time to the first non-empty refusal.
    #[must_use]
    pub fn first_refusal(&self) -> Option<Duration> {
        self.first_refusal
    }

    /// Time to the first non-empty reasoning.
    #[must_use]
    pub fn first_reasoning(&self) -> Option<Duration> {
        self.first_reasoning
    }

    /// Time to the last chunk, when one arrived.
    #[must_use]
    pub fn last_content(&self) -> Option<Duration> {
        self.last_content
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
}
