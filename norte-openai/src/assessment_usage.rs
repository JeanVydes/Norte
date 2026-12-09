//! Counters reported by the [Decisions wire](https://developers.openai.com/api/reference/resources/decisions/methods/create).
//! A missing field remains unreported for compatible deployments; a present field must match
//! its native type. Other protocols' field names are not aliases for these counters.
use norte_core::{Usage, wire::present};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
#[derive(Deserialize)]
pub(crate) struct Counts {
    #[serde(default, deserialize_with = "present")]
    input_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    output_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    total_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    input_tokens_details: Option<InputDetails>,
    #[serde(default, deserialize_with = "present")]
    output_tokens_details: Option<OutputDetails>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}
impl From<Counts> for Usage {
    fn from(c: Counts) -> Self {
        let mut u = Self::default();
        u.vendor = c.extra;
        u.input_tokens = c.input_tokens;
        u.output_tokens = c.output_tokens;
        // Keep the provider's reported total distinct from Usage::total_tokens(),
        // which computes a sum of the available input and output dimensions.
        if let Some(total) = c.total_tokens {
            u.vendor.insert("total_tokens".into(), total.into());
        }
        if let Some(d) = c.input_tokens_details {
            u.cache_read_tokens = d.cached_tokens;
            u.cache_write_tokens = d.cache_write_tokens;
            if !d.extra.is_empty() {
                u.vendor
                    .insert("input_tokens_details".into(), Value::Object(d.extra));
            }
        }
        if let Some(d) = c.output_tokens_details {
            u.reasoning_tokens = d.reasoning_tokens;
            if !d.extra.is_empty() {
                u.vendor
                    .insert("output_tokens_details".into(), Value::Object(d.extra));
            }
        }
        u
    }
}
#[derive(Deserialize)]
struct InputDetails {
    #[serde(default, deserialize_with = "present")]
    cached_tokens: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    cache_write_tokens: Option<u64>,
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}
#[derive(Deserialize)]
struct OutputDetails {
    #[serde(default, deserialize_with = "present")]
    reasoning_tokens: Option<u64>,
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_total_is_not_an_estimate_of_inputs_and_outputs() -> serde_json::Result<()> {
        let native: Counts = serde_json::from_str(
            r#"{"total_tokens":19,"prompt_tokens":7,"completion_tokens":12,"output_tokens_details":{"audio_tokens":4}}"#,
        )?;
        let usage = Usage::from(native);
        assert_eq!(
            (
                usage.input_tokens,
                usage.output_tokens,
                usage.audio_output_tokens
            ),
            (None, None, None)
        );
        assert_eq!(usage.vendor["total_tokens"], 19);
        assert_eq!(usage.vendor["prompt_tokens"], 7);
        assert_eq!(usage.vendor["completion_tokens"], 12);
        assert_eq!(usage.vendor["output_tokens_details"]["audio_tokens"], 4);
        Ok(())
    }

    #[test]
    fn malformed_reported_native_counters_are_not_opaque_extensions() {
        for input in [
            r#"{"total_tokens":"19"}"#,
            r#"{"total_tokens":null}"#,
            r#"{"input_tokens_details":null}"#,
            r#"{"output_tokens_details":{"reasoning_tokens":null}}"#,
            r#"{"input_tokens_details":{"cached_tokens":false}}"#,
            r#"{"output_tokens_details":{"reasoning_tokens":-1}}"#,
        ] {
            assert!(serde_json::from_str::<Counts>(input).is_err());
        }
    }
}
