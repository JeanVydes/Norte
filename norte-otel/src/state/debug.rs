//! A redacted `Debug`: the shape of the observation, never the provider's data.
//!
//! `Observation` is public and holds values a provider chose (the usage maps,
//! the resolved model, the request and response ids). Deriving `Debug` would
//! print them wherever a host logs an observation, so this prints what was
//! measured and whether metadata is present, and leaves the values to the
//! accessors that return them deliberately.

use std::fmt;

use super::Observation;

impl fmt::Debug for Observation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut fields = formatter.debug_struct("Observation");
        fields
            .field("elapsed", &self.elapsed())
            .field(
                "outcome",
                &self.outcome.as_ref().map(super::Outcome::as_str),
            )
            .field("event_count", &self.event_count)
            .field("chunk_count", &self.chunk_count)
            .field("text_chunks", &self.text_chunks)
            .field("reasoning_chunks", &self.reasoning_chunks)
            .field("tool_calls", &self.tool_calls)
            .field("max_gap", &self.max_gap)
            .field("body_bytes", &self.body_bytes)
            .field("body_chunks", &self.body_chunks)
            .field("http_status", &self.http_status)
            .field("retry_count", &self.retry_count)
            .field("first_event", &self.first_event)
            .field("first_content", &self.first_content)
            .field("first_text", &self.first_text)
            .field("first_refusal", &self.first_refusal)
            .field("first_reasoning", &self.first_reasoning)
            .field("last_content", &self.last_content)
            .field("last_gap", &self.last_gap)
            .field("first_body_chunk", &self.first_body_chunk);
        // The metadata is reported by presence: its value is the provider's,
        // and a log line is not where it is deliberately read.
        for (name, present) in [
            ("usage", self.usage.is_some()),
            ("finish_reasons", !self.finish_reasons.is_empty()),
            ("resolved_model", self.resolved_model.is_some()),
            ("request_id", self.request_id.is_some()),
            ("response_id", self.response_id.is_some()),
        ] {
            fields.field(name, &present);
        }
        // The instants are not printed: what they mean is already the elapsed
        // duration, and the rest of the fields is the provider's data.
        fields.finish_non_exhaustive()
    }
}
