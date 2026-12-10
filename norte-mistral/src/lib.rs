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
