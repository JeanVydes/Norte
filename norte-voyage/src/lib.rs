//! Native file batches on Voyage-compatible wires.
#![forbid(unsafe_code)]

pub mod batch;
/// Inspectable service routes and authentication requirements.
pub mod presets;

/// Indexed ranking wire and compatible profile-configured envelopes.
pub mod rerank;

/// Wire family name of the native file batch API.
pub const WIRE_BATCH: &str = "voyage.batch";

/// Wire family name of the native indexed reranking API.
pub const WIRE_RERANK: &str = "voyage.rerank";
