//! Normalized token events with the provider's unmapped counters preserved.
use norte_core::{Usage, realtime::RealtimeEvent};
use serde_json::Value;
use std::collections::BTreeMap;
/// Present zero counts are distinct from omission; unknown billing dimensions stay native.
#[must_use]
pub fn reported_tokens(
    input: Option<u64>,
    output: Option<u64>,
    vendor: BTreeMap<String, Value>,
) -> RealtimeEvent {
    let mut usage = Usage::default();
    usage.input_tokens = input;
    usage.output_tokens = output;
    usage.vendor = vendor;
    RealtimeEvent::Usage(usage)
}
