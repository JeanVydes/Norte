//! Typed native counters. Only unrecognized extension fields remain untyped.
use norte_core::Usage;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Deserialize)]
pub(crate) struct Counts {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}
impl From<Counts> for Usage {
    fn from(c: Counts) -> Self {
        let mut u = Self::default();
        u.vendor = c.extra;
        u.input_tokens = c.prompt_tokens;
        u.output_tokens = c.completion_tokens;
        u
    }
}
