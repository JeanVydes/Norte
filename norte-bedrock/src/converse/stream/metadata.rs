//! Reading what a `ConverseStream` frame says about usage, citations and why
//! the model stopped.
//!
//! Usage is the one place this wire needs care: Bedrock reports `inputTokens`
//! and the cache counters beside it, and whether the cached share is part of
//! the input count is not assumed here. The neutral contract says the cache
//! counters are part of the prompt, so the input is kept as reported and each
//! counter is preserved under its own key: nothing is summed that the provider
//! did not sum, and nothing is lost.

use std::collections::BTreeMap;

use norte_core::{Citation, CitationSource, FinishReason, Usage, VendorUsage};
use serde_json::Value;

/// The neutral reading of one Bedrock usage object.
pub(super) fn usage_of(usage: &Value, aliases: Option<&BTreeMap<String, String>>) -> Usage {
    let mut vendor = VendorUsage::new(usage);
    let input = vendor.take(&["inputTokens"]);
    let cache_read = vendor.take(&["cacheReadInputTokens"]);
    let cache_write = vendor.take(&["cacheWriteInputTokens"]);
    // `Usage` is non-exhaustive, so it is filled field by field from outside
    // its crate: every counter that is mapped is assigned here, in one place.
    let mut mapped = Usage::default();
    mapped.input_tokens = input;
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
    // `totalTokens` is the provider's own sum and the neutral vocabulary has
    // no field for it: it is kept, not recomputed, so the two can be compared.
    mapped.vendor = vendor.remainder();
    mapped
}

/// Writes `value` into the neutral counter `field` names, or into the extension
/// map when the vocabulary has no field by that name.
fn rename(usage: &mut Usage, field: &str, value: u64) {
    let slot = match field {
        "input_tokens" | "prompt_tokens" => &mut usage.input_tokens,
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

/// The neutral reason for a Bedrock `stopReason`.
///
/// The wire says `tool_use` itself, so a tool call seen earlier in the stream
/// never turns another reason into `ToolCalls`: a stream that hit its limit
/// with a half-written call is a length stop, not a valid call.
pub(super) fn finish_reason(reason: Option<&str>) -> FinishReason {
    match reason {
        Some("end_turn" | "stop_sequence") => FinishReason::Stop,
        Some("tool_use") => FinishReason::ToolCalls,
        Some("max_tokens" | "model_context_window_exceeded") => FinishReason::Length,
        Some("guardrail_intervened" | "content_filtered") => FinishReason::ContentFilter,
        Some(other) => FinishReason::Other(other.to_owned()),
        // No `messageStop` was read, which is a truncation the pipeline reports
        // before this is ever called.
        None => FinishReason::Other("no stop reason".to_owned()),
    }
}

/// Maps a vendor citation onto the neutral one.
///
/// A Bedrock citation names the document it came from, where in it, and
/// sometimes a URL; what the neutral model does not structure is kept whole
/// under this wire's namespace rather than guessed at.
pub(super) fn citation_of(value: &Value) -> Citation {
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let source = value.get("url").and_then(Value::as_str).map_or_else(
        || CitationSource::Extension {
            namespace: "bedrock".to_owned(),
            data: value.clone(),
        },
        |url| CitationSource::Url(url.to_owned()),
    );
    Citation { source, title }
}
