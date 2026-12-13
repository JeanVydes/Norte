//! Native System One decisions over a host-provided HTTP port.
#![forbid(unsafe_code)]
/// State-and-questions decision snapshots.
pub mod decision;

mod assessment_usage;

/// Inspectable service routes and authentication requirements.
pub mod presets;

/// Wire family name shared by hosted System One and compatible decision deployments.
pub const WIRE_DECISIONS: &str = "systemone.decisions";
