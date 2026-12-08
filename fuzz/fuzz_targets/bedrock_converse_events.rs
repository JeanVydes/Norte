#![no_main]

//! Arbitrary `ConverseStream` payloads into the wire decoder.
//!
//! Each fuzzed event is framed as AWS frames it, with the event name as a
//! header, so what is fuzzed is the payload the decoder reads: its invariants
//! (one state per block index, no content after `messageStop`, a typed error
//! instead of a panic) are what this checks.

use libfuzzer_sys::fuzz_target;
use norte_bedrock::converse::FuzzConverse;
use norte_bedrock::{BedrockContinuity, WIRE_CONVERSE};
use norte_core::{ModelId, ModelRef, ProviderId, WireFamily};

const EVENTS: [&str; 6] = [
    "messageStart",
    "contentBlockStart",
    "contentBlockDelta",
    "contentBlockStop",
    "messageStop",
    "metadata",
];

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut decoder = FuzzConverse::new(continuity());
    for (position, line) in text.lines().take(1024).enumerate() {
        let event = EVENTS.get(position % EVENTS.len()).copied().unwrap_or("metadata");
        if decoder.decode(event, line).is_err() {
            break;
        }
    }
});

fn continuity() -> BedrockContinuity {
    let model = ModelRef::new(
        ProviderId::new("bedrock").expect("provider"),
        ModelId::new("anthropic.claude-sonnet-4-5-v1:0").expect("model"),
    );
    BedrockContinuity::new(WireFamily::new(WIRE_CONVERSE).expect("family"), model)
}
