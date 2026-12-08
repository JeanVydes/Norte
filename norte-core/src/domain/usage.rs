//! Token accounting, with a place for what the vocabulary does not name.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Token accounting, with an extension map so new vendor counters survive a
/// round-trip instead of being lost.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Usage {
    /// Prompt tokens. The cache counters below are part of this count, so a
    /// cache share never exceeds the prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    /// Tokens the model produced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Reasoning tokens, where the provider separates them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    /// Tokens served from the provider's cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    /// Tokens written into the provider's cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    /// Audio input tokens, where the provider counts them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_input_tokens: Option<u64>,
    /// Audio output tokens, where the provider counts them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_output_tokens: Option<u64>,
    /// A counter with no neutral field, kept under its own key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extension: BTreeMap<String, u64>,
    /// What the vendor reported and this vocabulary does not model: the price a
    /// request cost, a flag, a breakdown with no neutral field — and whatever a
    /// vendor ships that this crate has never heard of. Kept verbatim, so the
    /// parser is not where an unknown field dies.
    ///
    /// An adapter fills it through [`VendorUsage`], which also keeps the two
    /// sides honest: claiming is what removes a field from here, so a field an
    /// adapter forgets to map is visible rather than lost.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vendor: BTreeMap<String, Value>,
}

impl Usage {
    /// Input plus output tokens, as far as the provider reported them.
    #[must_use]
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens
            .unwrap_or(0)
            .saturating_add(self.output_tokens.unwrap_or(0))
    }
}

/// Reads one vendor usage object into the neutral counters.
///
/// A vendor reports more than this vocabulary names, and the vocabulary grows
/// slower than the vendors do: an `OpenAI`-compatible payload carries `cost` and
/// `is_byok`, Anthropic a `cache_creation` breakdown, Gemini token detail
/// arrays. An adapter claims here what it models — [`take`](Self::take) removes a
/// counter from the object — and [`remainder`](Self::remainder) hands back
/// everything no claim touched, which lands in [`Usage::vendor`].
#[derive(Debug)]
pub struct VendorUsage {
    left: Value,
}

impl VendorUsage {
    /// Starts a read of one vendor usage object.
    #[must_use]
    pub fn new(vendor: &Value) -> Self {
        Self {
            left: vendor.clone(),
        }
    }

    /// Claims the counter at `path`, returning it and removing it from the
    /// remainder.
    ///
    /// A value that is not an unsigned integer stays where it is: a vendor that
    /// reports a count as a string or a float belongs in `vendor`, not in a
    /// deprecated, coerced neutral field.
    pub fn take(&mut self, path: &[&str]) -> Option<u64> {
        let (last, parents) = path.split_last()?;
        let mut cursor = &mut self.left;
        for step in parents {
            cursor = cursor.get_mut(*step)?;
        }
        let claimed = cursor.get(*last)?.as_u64()?;
        cursor.as_object_mut()?.remove(*last);
        Some(claimed)
    }

    /// Everything no claim touched, with the objects the claims emptied pruned
    /// away: a payload that is fully modelled leaves no map at all.
    #[must_use]
    pub fn remainder(self) -> BTreeMap<String, Value> {
        prune(self.left)
    }
}

/// The fields of a vendor object that no claim touched. An object whose every
/// field was claimed is dropped; a field that is not an object is kept whole.
fn prune(value: Value) -> BTreeMap<String, Value> {
    let Value::Object(map) = value else {
        // A usage payload that is not an object has no fields to keep.
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(key, field)| {
            if !field.is_object() {
                return Some((key, field));
            }
            let kept = prune(field);
            (!kept.is_empty()).then(|| (key, Value::Object(kept.into_iter().collect())))
        })
        .collect()
}
