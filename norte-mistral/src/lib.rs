//! Native file jobs, classification and moderation on Mistral-compatible wires.
#![forbid(unsafe_code)]
mod assessment_chat;
pub mod batch;
pub mod classification;
pub mod moderation;

mod assessment_rows;

mod assessment_usage;
