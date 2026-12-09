//! Typed native counters. Only unrecognized extension fields remain untyped.
use norte_core::Usage;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Deserialize)]
pub(crate) struct Counts {
    total_input_tokens: Option<u64>,
    total_output_tokens: Option<u64>,
    total_cached_tokens: Option<u64>,
    total_thought_tokens: Option<u64>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}
impl From<Counts> for Usage {
    fn from(c: Counts) -> Self {
        let mut u = Self::default();
        u.vendor = c.extra;
        u.input_tokens = c.total_input_tokens;
        u.output_tokens = c.total_output_tokens;
        u.cache_read_tokens = c.total_cached_tokens;
        u.reasoning_tokens = c.total_thought_tokens;
        u
    }
}
