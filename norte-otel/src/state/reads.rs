//! What an observation reports once the stream is over.
//!
//! Every accessor is a read of the constant-size state: the timings of the
//! firsts, the final usage snapshot and what the provider said about the
//! response. Nothing here touches the stream.

use std::time::Duration;

use norte_core::Usage;

use super::Observation;

impl Observation {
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
}
