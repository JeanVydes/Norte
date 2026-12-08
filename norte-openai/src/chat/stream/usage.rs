//! Reading a vendor's usage object, with the counters it names its own way.
//!
//! The neutral vocabulary names the counters every vendor shares; a vendor that
//! spells one differently says so with [`Quirk::UsageFieldAliases`], a map from
//! its name to the neutral one. And a stream may report usage as a running
//! total, as deltas, or once at the end ([`Quirk::StreamUsageMode`]), so the
//! reader keeps what it has read and answers with the total either way.

use norte_core::{Usage, VendorUsage};
use norte_http::{Quirk, Quirks, StreamUsageMode};
use serde_json::Value;

/// Reads usage across a stream.
#[derive(Clone, Debug, Default)]
pub(super) struct UsageReader {
    aliases: Option<std::collections::BTreeMap<String, String>>,
    mode: Option<StreamUsageMode>,
    /// The total read so far, for a wire that sends deltas.
    total: Usage,
}

impl UsageReader {
    /// A reader for what `quirks` declares.
    pub(super) fn new(quirks: &Quirks) -> Self {
        Self {
            aliases: quirks.iter().find_map(|quirk| match quirk {
                Quirk::UsageFieldAliases { fields } => Some(fields.clone()),
                _ => None,
            }),
            mode: quirks.iter().find_map(|quirk| match quirk {
                Quirk::StreamUsageMode(mode) => Some(*mode),
                _ => None,
            }),
            total: Usage::default(),
        }
    }

    /// Reads one vendor usage object and answers with the total it means.
    pub(super) fn read(&mut self, usage: &Value) -> Usage {
        let mut mapped = neutral(usage);
        if let Some(aliases) = &self.aliases {
            for (vendor, field) in aliases {
                let Some(value) = mapped.vendor.get(vendor).and_then(Value::as_u64) else {
                    continue;
                };
                set(&mut mapped, field, value);
                mapped.vendor.remove(vendor);
            }
        }
        if self.mode == Some(StreamUsageMode::Incremental) {
            add(&mut self.total, &mapped);
            self.total.clone()
        } else {
            self.total = mapped.clone();
            mapped
        }
    }
}

/// Reads the vendor's usage object into the neutral counters, and keeps
/// everything the neutral vocabulary does not model in [`Usage::vendor`].
fn neutral(usage: &Value) -> Usage {
    let mut vendor = VendorUsage::new(usage);
    let mut mapped = Usage::default();
    mapped.input_tokens = vendor.take(&["prompt_tokens"]);
    mapped.output_tokens = vendor.take(&["completion_tokens"]);
    mapped.reasoning_tokens = vendor.take(&["completion_tokens_details", "reasoning_tokens"]);
    mapped.cache_read_tokens = vendor.take(&["prompt_tokens_details", "cached_tokens"]);
    mapped.cache_write_tokens = vendor.take(&["prompt_tokens_details", "cache_write_tokens"]);
    mapped.audio_input_tokens = vendor.take(&["prompt_tokens_details", "audio_tokens"]);
    mapped.audio_output_tokens = vendor.take(&["completion_tokens_details", "audio_tokens"]);
    for (field, path) in [
        (
            "prompt_text_tokens",
            ["prompt_tokens_details", "text_tokens"],
        ),
        (
            "prompt_image_tokens",
            ["prompt_tokens_details", "image_tokens"],
        ),
        (
            "completion_text_tokens",
            ["completion_tokens_details", "text_tokens"],
        ),
        (
            "accepted_prediction_tokens",
            ["completion_tokens_details", "accepted_prediction_tokens"],
        ),
        (
            "rejected_prediction_tokens",
            ["completion_tokens_details", "rejected_prediction_tokens"],
        ),
    ] {
        if let Some(value) = vendor.take(&path) {
            mapped.extension.insert(field.to_owned(), value);
        }
    }
    mapped.vendor = vendor.remainder();
    mapped
}

/// Writes `value` into the neutral field `field` names, or into the extension
/// map when the vocabulary has no field by that name.
fn set(usage: &mut Usage, field: &str, value: u64) {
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

/// Adds one reading to a running total, for a wire that sends deltas.
fn add(total: &mut Usage, delta: &Usage) {
    total.input_tokens = sum(total.input_tokens, delta.input_tokens);
    total.output_tokens = sum(total.output_tokens, delta.output_tokens);
    total.reasoning_tokens = sum(total.reasoning_tokens, delta.reasoning_tokens);
    total.cache_read_tokens = sum(total.cache_read_tokens, delta.cache_read_tokens);
    total.cache_write_tokens = sum(total.cache_write_tokens, delta.cache_write_tokens);
    total.audio_input_tokens = sum(total.audio_input_tokens, delta.audio_input_tokens);
    total.audio_output_tokens = sum(total.audio_output_tokens, delta.audio_output_tokens);
    for (field, value) in &delta.extension {
        let entry = total.extension.entry(field.clone()).or_insert(0);
        *entry = entry.saturating_add(*value);
    }
}

fn sum(total: Option<u64>, delta: Option<u64>) -> Option<u64> {
    match (total, delta) {
        (Some(total), Some(delta)) => Some(total.saturating_add(delta)),
        (total, delta) => total.or(delta),
    }
}
