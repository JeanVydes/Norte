//! The set a profile declares, and what a quirk says about itself.
//!
//! [`Quirks`] is a [`BTreeSet`], so iteration is in enum order and deterministic,
//! and a quirk that carries data is distinct from the same variant with other
//! data: the profile validation is what refuses two of one variant.

use std::collections::{BTreeMap, BTreeSet};

use super::Quirk;

impl Quirk {
    /// A quirk the host defines, with no fields.
    #[must_use]
    pub fn host(name: impl Into<String>) -> Self {
        Self::Host {
            name: name.into(),
            fields: BTreeMap::new(),
        }
    }

    /// Whether this is a host's own quirk, which no adapter interprets.
    #[must_use]
    pub fn is_host(&self) -> bool {
        matches!(self, Self::Host { .. })
    }
}

/// An ordered set of [`Quirk`]s with the standard [`BTreeSet`] API.
///
/// Iteration borrows the quirks in deterministic enum order. Serialization is
/// an array of snake-case names, such as `["no_stream_usage", "no_prompt_cache_key"]`,
/// and a quirk that carries data is an object, such as
/// `{"max_tokens_field": "max_completion_tokens"}`.
pub type Quirks = BTreeSet<Quirk>;
