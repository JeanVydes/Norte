//! The native counters in both incremental and completed Messages responses.
use norte_core::Usage;
use norte_http::{Quirk, Quirks};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) fn usage_aliases(quirks: &Quirks) -> Option<&BTreeMap<String, String>> {
    quirks.iter().find_map(|quirk| match quirk {
        Quirk::UsageFieldAliases { fields } => Some(fields),
        _ => None,
    })
}

// The input field counts only tokens not already served from or written to cache.
#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct NativeUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    output_tokens_details: Option<OutputDetails>,
    #[serde(flatten)]
    other: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct OutputDetails {
    thinking_tokens: Option<u64>,
    #[serde(flatten)]
    other: BTreeMap<String, Value>,
}

impl NativeUsage {
    /// Overlay the cumulative counters that actually arrived in one SSE frame.
    pub(super) fn merge(&mut self, patch: Self) {
        self.input_tokens = patch.input_tokens.or(self.input_tokens);
        self.output_tokens = patch.output_tokens.or(self.output_tokens);
        self.cache_read_input_tokens = patch
            .cache_read_input_tokens
            .or(self.cache_read_input_tokens);
        self.cache_creation_input_tokens = patch
            .cache_creation_input_tokens
            .or(self.cache_creation_input_tokens);
        if let Some(details) = patch.output_tokens_details {
            let dest = self
                .output_tokens_details
                .get_or_insert_with(OutputDetails::default);
            dest.thinking_tokens = details.thinking_tokens.or(dest.thinking_tokens);
            merge_extensions(&mut dest.other, details.other);
        }
        merge_extensions(&mut self.other, patch.other);
    }

    // A profile can rename a native counter as well as a vendor-specific one.
    fn take(&mut self, name: &str) -> Option<u64> {
        match name {
            "input_tokens" => self.input_tokens.take(),
            "output_tokens" => self.output_tokens.take(),
            "cache_read_input_tokens" => self.cache_read_input_tokens.take(),
            "cache_creation_input_tokens" => self.cache_creation_input_tokens.take(),
            other => {
                let value = self.other.get(other)?.as_u64()?;
                self.other.remove(other);
                Some(value)
            }
        }
    }
    pub(super) fn normalize(mut self, aliases: Option<&BTreeMap<String, String>>) -> Usage {
        let renamed: Vec<_> = aliases
            .into_iter()
            .flatten()
            .filter_map(|(source, target)| self.take(source).map(|n| (target, n)))
            .collect();
        let mut usage = Usage::default();
        usage.input_tokens = self.input_tokens.map(|input| {
            input
                .saturating_add(self.cache_read_input_tokens.unwrap_or_default())
                .saturating_add(self.cache_creation_input_tokens.unwrap_or_default())
        });
        usage.cache_read_tokens = self.cache_read_input_tokens;
        usage.cache_write_tokens = self.cache_creation_input_tokens;
        usage.output_tokens = self.output_tokens;
        usage.vendor = self.other;
        if let Some(details) = self.output_tokens_details {
            usage.reasoning_tokens = details.thinking_tokens;
            if !details.other.is_empty() {
                usage.vendor.insert(
                    "output_tokens_details".into(),
                    Value::Object(details.other.into_iter().collect()),
                );
            }
        }
        for (neutral, value) in renamed {
            let slot = match neutral.as_str() {
                "input_tokens" | "prompt_tokens" => &mut usage.input_tokens,
                "output_tokens" | "completion_tokens" => &mut usage.output_tokens,
                "reasoning_tokens" => &mut usage.reasoning_tokens,
                "cache_read_tokens" => &mut usage.cache_read_tokens,
                "cache_write_tokens" => &mut usage.cache_write_tokens,
                "audio_input_tokens" => &mut usage.audio_input_tokens,
                "audio_output_tokens" => &mut usage.audio_output_tokens,
                _ => {
                    usage.extension.insert(neutral.clone(), value);
                    continue;
                }
            };
            *slot = Some(value);
        }
        usage
    }
}

fn merge_extensions(into: &mut BTreeMap<String, Value>, from: BTreeMap<String, Value>) {
    use std::collections::btree_map::Entry;
    for (key, value) in from {
        match into.entry(key) {
            Entry::Occupied(mut slot) => norte_core::wire::merge(slot.get_mut(), &value),
            Entry::Vacant(slot) => {
                slot.insert(value);
            }
        }
    }
}
