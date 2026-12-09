//! Native file batches on Voyage-compatible wires.
#![forbid(unsafe_code)]
pub mod batch;

/// Indexed ranking wire and compatible profile-configured envelopes.
pub mod rerank;

/// Optional deployment presets; callers may still inject any compatible profile.
pub mod presets;
