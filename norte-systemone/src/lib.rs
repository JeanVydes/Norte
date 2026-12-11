//! Native System One decisions over a host-provided HTTP port.
#![forbid(unsafe_code)]
/// State-and-questions decision snapshots.
pub mod decision;

mod assessment_usage;

/// Inspectable service routes and authentication requirements.
pub mod presets;
