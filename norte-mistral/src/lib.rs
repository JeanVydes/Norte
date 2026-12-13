//! Native file jobs, classification and moderation on Mistral-compatible wires.
#![forbid(unsafe_code)]

mod assessment_chat;
pub mod batch;
pub mod classification;
pub mod moderation;
/// Inspectable service routes and authentication requirements.
pub mod presets;

mod assessment_rows;

mod assessment_usage;
/// Wire family name of the native batch API.
pub const WIRE_BATCH: &str = "mistral.batch";

/// Wire family name of native text and chat classification.
pub const WIRE_CLASSIFICATION: &str = "mistral.classification";

/// Wire family name of native chat moderation.
pub const WIRE_MODERATION: &str = "mistral.moderation";
