//! Reading what a `ConverseStream` metadata frame says about usage.
//!
//! Bedrock reports `inputTokens` *without* the tokens served from or written to
//! the prompt cache, and `norte_core::Usage` documents the opposite: the cache
//! counters are part of `input_tokens`, so a cache share never exceeds the
//! prompt. The neutral input is therefore the sum, computed with checked
//! arithmetic, and each cache counter stays in its own field.
//!
//! A counter that is absent is unknown, not zero: it contributes nothing to
//! the sum (the provider did not report it) but its neutral field stays `None`.
//! The unsummed input is kept beside the vendor's own total, so nothing the
//! provider said is lost, and every field no claim touched lands in
//! [`Usage::vendor`] verbatim.

use std::collections::BTreeMap;

use norte_core::{Error, Usage, VendorUsage};
use serde_json::Value;

/// The neutral reading of one Bedrock usage object.
///
/// # Errors
///
/// Returns a codec error when the input plus its cache counters overflow a
/// `u64`, which the provider would have to report to make the neutral total
/// meaningless.
pub(crate) fn usage_of(
    usage: &Value,
    aliases: Option<&BTreeMap<String, String>>,
) -> norte_core::Result<Usage> {
    let mut vendor = VendorUsage::new(usage);
    let input = vendor.take(&["inputTokens"]);
    let cache_read = vendor.take(&["cacheReadInputTokens"]);
    let cache_write = vendor.take(&["cacheWriteInputTokens"]);
    let mut mapped = Usage::default();
    mapped.input_tokens = match input {
        Some(input) => Some(
            input
                .checked_add(cache_read.unwrap_or(0))
                .and_then(|sum| sum.checked_add(cache_write.unwrap_or(0)))
                .ok_or_else(|| {
                    Error::Codec(
                        "bedrock wire: input tokens plus cache counters overflow a u64".to_owned(),
                    )
                })?,
        ),
        None => None,
    };
    mapped.output_tokens = vendor.take(&["outputTokens"]);
    mapped.cache_read_tokens = cache_read;
    mapped.cache_write_tokens = cache_write;
    if let Some(aliases) = aliases {
        for (vendor_name, neutral) in aliases {
            if let Some(value) = vendor.take(&[vendor_name.as_str()]) {
                rename(&mut mapped, neutral, value);
            }
        }
    }
    mapped.vendor = vendor.remainder();
    Ok(mapped)
}

/// Writes `value` into the neutral counter `field` names, or into the extension
/// map when the vocabulary has no field by that name.
///
/// An alias that names a counter already normalized cannot undo the sum: the
/// neutral input is what the provider's counter plus its cache means, so an
/// alias for `input_tokens` is left in the remainder, as vendor metadata,
/// instead of replacing it.
fn rename(usage: &mut Usage, field: &str, value: u64) {
    if field == "input_tokens" || field == "prompt_tokens" {
        usage.extension.insert(field.to_owned(), value);
        return;
    }
    let slot = match field {
        "output_tokens" | "completion_tokens" => &mut usage.output_tokens,
        "reasoning_tokens" => &mut usage.reasoning_tokens,
        "cache_read_tokens" => &mut usage.cache_read_tokens,
        "cache_write_tokens" => &mut usage.cache_write_tokens,
        "audio_input_tokens" => &mut usage.audio_input_tokens,
        "audio_output_tokens" => &mut usage.audio_output_tokens,
        other => {
            usage.extension.insert(other.to_owned(), value);
            return;
        }
    };
    *slot = Some(value);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(value: &serde_json::Value) -> Usage {
        usage_of(value, None).expect("usage")
    }

    #[test]
    fn without_caching_the_input_is_what_bedrock_said() {
        let mapped = usage(&serde_json::json!({ "inputTokens": 10, "outputTokens": 2 }));
        assert_eq!(mapped.input_tokens, Some(10));
        assert_eq!(mapped.output_tokens, Some(2));
        assert_eq!(mapped.cache_read_tokens, None);
        assert_eq!(mapped.cache_write_tokens, None);
    }

    #[test]
    fn a_cache_read_is_part_of_the_neutral_input() {
        let mapped = usage(&serde_json::json!({
            "inputTokens": 100,
            "cacheReadInputTokens": 9000,
            "outputTokens": 200
        }));
        assert_eq!(mapped.input_tokens, Some(9100));
        assert_eq!(mapped.cache_read_tokens, Some(9000));
        assert_eq!(mapped.cache_write_tokens, None);
    }

    #[test]
    fn a_cache_write_is_part_of_the_neutral_input() {
        let mapped = usage(&serde_json::json!({
            "inputTokens": 100,
            "cacheWriteInputTokens": 900
        }));
        assert_eq!(mapped.input_tokens, Some(1000));
        assert_eq!(mapped.cache_write_tokens, Some(900));
        assert_eq!(mapped.cache_read_tokens, None);
    }

    #[test]
    fn both_cache_counters_add_up() {
        let mapped = usage(&serde_json::json!({
            "inputTokens": 100,
            "cacheReadInputTokens": 9000,
            "cacheWriteInputTokens": 900,
            "outputTokens": 200
        }));
        assert_eq!(mapped.input_tokens, Some(10000));
        assert_eq!(mapped.cache_read_tokens, Some(9000));
        assert_eq!(mapped.cache_write_tokens, Some(900));
        assert_eq!(mapped.output_tokens, Some(200));
    }

    #[test]
    fn an_absent_input_stays_unknown() {
        let mapped = usage(&serde_json::json!({ "cacheReadInputTokens": 5 }));
        assert_eq!(mapped.input_tokens, None, "no input was reported to sum");
        assert_eq!(mapped.cache_read_tokens, Some(5));
    }

    #[test]
    fn an_overflow_is_an_error_not_a_wrapped_total() {
        let error = usage_of(
            &serde_json::json!({
                "inputTokens": u64::MAX,
                "cacheReadInputTokens": 1
            }),
            None,
        )
        .expect_err("overflow");
        assert!(error.to_string().contains("overflow"), "{error}");
    }

    #[test]
    fn the_providers_own_fields_survive() {
        let mapped = usage(&serde_json::json!({
            "inputTokens": 100,
            "cacheReadInputTokens": 10,
            "totalTokens": 300,
            "cacheDetails": [{ "ttl": "5m", "count": 2 }]
        }));
        assert_eq!(
            mapped.vendor.get("totalTokens").and_then(Value::as_u64),
            Some(300),
            "the provider's total is kept, not recomputed"
        );
        assert!(mapped.vendor.contains_key("cacheDetails"));
    }

    #[test]
    fn an_alias_renames_a_counter_the_vocabulary_has() {
        let aliases = BTreeMap::from([("promptCount".to_owned(), "output_tokens".to_owned())]);
        let mapped = usage_of(
            &serde_json::json!({ "inputTokens": 1, "promptCount": 7 }),
            Some(&aliases),
        )
        .expect("usage");
        assert_eq!(mapped.output_tokens, Some(7));
    }

    #[test]
    fn an_alias_cannot_undo_the_input_sum() {
        let aliases = BTreeMap::from([("extra".to_owned(), "input_tokens".to_owned())]);
        let mapped = usage_of(
            &serde_json::json!({ "inputTokens": 100, "cacheReadInputTokens": 9, "extra": 1 }),
            Some(&aliases),
        )
        .expect("usage");
        assert_eq!(mapped.input_tokens, Some(109), "the sum is the input");
        assert_eq!(
            mapped.extension.get("input_tokens"),
            Some(&1),
            "the alias is kept under its own name, not written over the sum"
        );
    }
}
