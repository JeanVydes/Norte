//! Combined model input and output modality declarations.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Modality, ModalityLimits};
use crate::error::{Error, Result};

/// What the model accepts on input and can produce on output. Input modalities
/// carry the host's limits; output modalities are a plain set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ModalityCapabilities {
    /// The accepted input modalities, each with its limits.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) input: BTreeMap<Modality, ModalityLimits>,
    /// The modalities the model can produce.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) output: BTreeSet<Modality>,
}

impl ModalityCapabilities {
    /// Starts a builder for a neutral input/output modality declaration.
    #[must_use]
    pub fn builder() -> ModalityCapabilitiesBuilder {
        ModalityCapabilitiesBuilder::default()
    }

    /// Declared input modalities and their limits.
    #[must_use]
    pub fn input(&self) -> &BTreeMap<Modality, ModalityLimits> {
        &self.input
    }

    /// Declared output modalities.
    #[must_use]
    pub fn output(&self) -> &BTreeSet<Modality> {
        &self.output
    }

    /// Whether `modality` is accepted on input.
    #[must_use]
    pub fn supports_input(&self, modality: Modality) -> bool {
        self.input.contains_key(&modality)
    }

    /// Whether `modality` is produced on output.
    #[must_use]
    pub fn supports_output(&self, modality: Modality) -> bool {
        self.output.contains(&modality)
    }

    /// The limits configured for an input modality.
    #[must_use]
    pub fn limits(&self, modality: Modality) -> Option<&ModalityLimits> {
        self.input.get(&modality)
    }
}

/// Builder for shared modality capability declarations.
#[derive(Clone, Debug, Default)]
pub struct ModalityCapabilitiesBuilder {
    capabilities: ModalityCapabilities,
}

impl ModalityCapabilitiesBuilder {
    /// Declares an input modality with no additional host limits.
    #[must_use]
    pub fn input(mut self, modality: Modality) -> Self {
        self.capabilities.input.entry(modality).or_default();
        self
    }

    /// Declares an input modality with host-defined limits.
    #[must_use]
    pub fn input_limits(mut self, modality: Modality, limits: ModalityLimits) -> Self {
        self.capabilities.input.insert(modality, limits);
        self
    }

    /// Declares one output modality.
    #[must_use]
    pub fn output(mut self, modality: Modality) -> Self {
        self.capabilities.output.insert(modality);
        self
    }

    /// Merges another declaration, intersecting constraints for shared input modalities.
    ///
    /// When both declarations constrain MIME types, their intersection is used;
    /// an empty intersection is a conflict. Numeric limits compose by taking the
    /// lower maximum. An absent limit means unrestricted and therefore yields to
    /// a configured limit.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when two MIME constraints for one input
    /// modality have no common accepted type.
    pub fn extend(mut self, other: &ModalityCapabilities) -> Result<Self> {
        for (modality, limits) in &other.input {
            match self.capabilities.input.get_mut(modality) {
                Some(existing) => merge_modality_limits(*modality, existing, limits)?,
                None => {
                    self.capabilities.input.insert(*modality, limits.clone());
                }
            }
        }
        self.capabilities
            .output
            .extend(other.output.iter().copied());
        Ok(self)
    }

    /// Finishes this infallible declaration.
    #[must_use]
    pub fn build(self) -> ModalityCapabilities {
        self.capabilities
    }
}

fn merge_modality_limits(
    modality: Modality,
    existing: &mut ModalityLimits,
    incoming: &ModalityLimits,
) -> Result<()> {
    let mime_types = match (
        existing.mime_types.is_empty(),
        incoming.mime_types.is_empty(),
    ) {
        (true, true) => BTreeSet::new(),
        (true, false) => incoming.mime_types.clone(),
        (false, true) => existing.mime_types.clone(),
        (false, false) => {
            let intersection: BTreeSet<_> = existing
                .mime_types
                .intersection(&incoming.mime_types)
                .cloned()
                .collect();
            if intersection.is_empty() {
                return Err(Error::InvalidInput(format!(
                    "conflicting MIME limits for input modality {modality:?}"
                )));
            }
            intersection
        }
    };
    existing.mime_types = mime_types;
    existing.max_bytes = min_option(existing.max_bytes, incoming.max_bytes);
    existing.max_count = min_option(existing.max_count, incoming.max_count);
    Ok(())
}

fn min_option<T: Ord + Copy>(left: Option<T>, right: Option<T>) -> Option<T> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}
