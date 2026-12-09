//! Native System One decisions over a host-provided HTTP port.
#![forbid(unsafe_code)]
/// State-and-questions decision snapshots.
pub mod decision;

mod assessment_usage;

/// Optional deployment presets; callers may still inject any compatible profile.
pub mod presets;
