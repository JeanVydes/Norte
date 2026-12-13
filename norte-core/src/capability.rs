use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::domain::media::{MediaKind, MimeType};
use crate::domain::part::Part;
use crate::error::{Error, Result};
use crate::id::ModelRef;
use crate::model::{GenerationParams, MAX_TOP_LOGPROBS, ModelRequest};
use crate::tool::ToolSpec;
use norte_types::{GenerationSupport, ParameterSupport};

mod reasoning;
pub use reasoning::{Reasoning, ReasoningBuilder, ReasoningEffort, ReasoningRequest};

pub use norte_types::Modality;
impl From<MediaKind> for Modality {
    fn from(kind: MediaKind) -> Self {
        match kind {
            MediaKind::Image => Modality::Image,
            MediaKind::Audio => Modality::Audio,
            MediaKind::Video => Modality::Video,
            MediaKind::Document => Modality::Document,
        }
    }
}

/// Per-modality limits supplied by the host. Every field is optional and an
/// empty set means "no restriction": the framework enforces only what the host
/// configures, so it never needs to know any model.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ModalityLimits {
    /// Accepted MIME types. Empty means any MIME type is accepted.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    mime_types: BTreeSet<MimeType>,
    /// Maximum inline payload size in bytes, when the bytes travel with the part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    max_bytes: Option<u64>,
    /// Maximum number of parts of this modality per request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    max_count: Option<u32>,
}

impl ModalityLimits {
    /// Starts a builder for host-local modality constraints.
    #[must_use]
    pub fn builder() -> ModalityLimitsBuilder {
        ModalityLimitsBuilder::default()
    }

    /// Accepted MIME types. An empty set accepts any MIME type.
    #[must_use]
    pub fn mime_types(&self) -> &BTreeSet<MimeType> {
        &self.mime_types
    }

    /// Maximum inline payload size, when configured.
    #[must_use]
    pub fn max_bytes(&self) -> Option<u64> {
        self.max_bytes
    }

    /// Maximum number of parts in one request, when configured.
    #[must_use]
    pub fn max_count(&self) -> Option<u32> {
        self.max_count
    }

    /// Whether the limits accept a MIME type; no configured types accepts any.
    #[must_use]
    pub fn accepts_mime(&self, mime: &MimeType) -> bool {
        self.mime_types.is_empty() || self.mime_types.contains(mime)
    }
}

impl<'de> Deserialize<'de> for ModalityLimits {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Repr {
            #[serde(default)]
            mime_types: BTreeSet<MimeType>,
            #[serde(default)]
            max_bytes: Option<u64>,
            #[serde(default)]
            max_count: Option<u32>,
        }
        let value = Repr::deserialize(deserializer)?;
        let limits = ModalityLimits {
            mime_types: value.mime_types,
            max_bytes: value.max_bytes,
            max_count: value.max_count,
        };
        limits.validate().map_err(serde::de::Error::custom)?;
        Ok(limits)
    }
}

impl ModalityLimits {
    fn validate(&self) -> Result<()> {
        if self.max_bytes == Some(0) || self.max_count == Some(0) {
            return Err(Error::InvalidInput(
                "modality limits must be positive when specified".into(),
            ));
        }
        Ok(())
    }
}

/// Builder for [`ModalityLimits`].
#[derive(Clone, Debug, Default)]
pub struct ModalityLimitsBuilder {
    limits: ModalityLimits,
}

impl ModalityLimitsBuilder {
    /// Adds one accepted MIME type.
    #[must_use]
    pub fn mime_type(mut self, mime: MimeType) -> Self {
        self.limits.mime_types.insert(mime);
        self
    }

    /// Adds each accepted MIME type.
    #[must_use]
    pub fn mime_types(mut self, mime_types: impl IntoIterator<Item = MimeType>) -> Self {
        self.limits.mime_types.extend(mime_types);
        self
    }

    /// Sets the maximum inline byte length.
    #[must_use]
    pub fn max_bytes(mut self, bytes: u64) -> Self {
        self.limits.max_bytes = Some(bytes);
        self
    }

    /// Sets the maximum number of parts of this modality.
    #[must_use]
    pub fn max_count(mut self, count: u32) -> Self {
        self.limits.max_count = Some(count);
        self
    }

    /// Validates and finishes the limits.
    ///
    /// # Errors
    ///
    /// Returns an error when a configured byte or part limit is zero.
    pub fn build(self) -> Result<ModalityLimits> {
        self.limits.validate()?;
        Ok(self.limits)
    }
}

/// What the model accepts on input and can produce on output. Input modalities
/// carry the host's limits; output modalities are a plain set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ModalityCapabilities {
    /// The accepted input modalities, each with its limits.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    input: BTreeMap<Modality, ModalityLimits>,
    /// The modalities the model can produce.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    output: BTreeSet<Modality>,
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

/// How a tool reaches the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ToolKind {
    /// A function the host executes.
    Function,
    /// A tool the provider executes itself.
    ProviderExecuted,
    /// A declaration the provider supplies and the host does not execute.
    ProviderSchema,
}

/// How finely the model streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StreamingGranularity {
    /// As deltas within a part.
    Delta,
    /// One part at a time.
    Part,
    /// Not at all.
    Disabled,
}

/// A prompt-cache mechanism supported by the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CacheMechanism {
    /// The provider caches prefixes on its own.
    Automatic,
    /// The host marks the content that may be cached.
    Explicit,
}

/// Independent on/off capabilities. They are a closed, typed set instead of
/// loose booleans so hosts and adapters stay in sync as providers evolve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Feature {
    /// The model attaches citations to text.
    Citations,
    /// The model can ask for several calls in one turn.
    ParallelToolCalls,
    /// The host can force a tool call.
    ForcedToolChoice,
    /// Token-level log probabilities (`top_logprobs`) for a turn.
    Logprobs,
}

/// The kinds of structured output a model can produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum StructuredOutputMode {
    /// Valid JSON of any shape.
    JsonObject,
    /// JSON that follows a supplied schema.
    JsonSchema,
    /// A schema the provider enforces exactly.
    StrictSchema,
}

mod builder;
mod descriptor;
mod request;

pub use builder::*;
pub use descriptor::*;

#[cfg(test)]
mod tests;
