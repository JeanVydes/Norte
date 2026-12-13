//! Native decision, classification, and moderation wire fixtures.
#![cfg(not(target_arch = "wasm32"))]
#[path = "assessment/cancellation.rs"]
mod cancellation;
#[path = "assessment/chat.rs"]
mod chat;
#[path = "assessment/classification.rs"]
mod classification;
#[path = "assessment/duplicate_keys.rs"]
mod duplicate_keys;
#[path = "assessment/gemini.rs"]
mod gemini;
#[path = "assessment/moderation.rs"]
mod moderation;
#[path = "assessment/ports.rs"]
mod ports;
#[path = "assessment/support/mod.rs"]
mod support;
#[path = "assessment/wires.rs"]
mod wires;
