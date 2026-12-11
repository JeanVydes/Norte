use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::domain::media::{MediaKind, MimeType};
use crate::domain::part::Part;
use crate::error::{Error, Result};
use crate::id::ModelRef;
use crate::model::{GenerationParams, MAX_TOP_LOGPROBS, ModelRequest};
use crate::tool::ToolSpec;
use norte_types::{GenerationSupport, ParameterSupport};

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
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ModalityLimits {
    /// Accepted MIME types. Empty means any MIME type is accepted.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub mime_types: BTreeSet<MimeType>,
    /// Maximum inline payload size in bytes, when the bytes travel with the part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    /// Maximum number of parts of this modality per request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_count: Option<u32>,
}

impl ModalityLimits {
    /// Whether the limits accept a MIME type; no configured types accepts any.
    #[must_use]
    pub fn accepts_mime(&self, mime: &MimeType) -> bool {
        self.mime_types.is_empty() || self.mime_types.contains(mime)
    }
}

/// What the model accepts on input and can produce on output. Input modalities
/// carry the host's limits; output modalities are a plain set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ModalityCapabilities {
    /// The accepted input modalities, each with its limits.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub input: BTreeMap<Modality, ModalityLimits>,
    /// The modalities the model can produce.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub output: BTreeSet<Modality>,
}

impl ModalityCapabilities {
    /// Input modalities without extra limits, and output modalities.
    #[must_use]
    pub fn new(
        input: impl IntoIterator<Item = Modality>,
        output: impl IntoIterator<Item = Modality>,
    ) -> Self {
        Self {
            input: input
                .into_iter()
                .map(|m| (m, ModalityLimits::default()))
                .collect(),
            output: output.into_iter().collect(),
        }
    }

    /// Accepts `modality` on input under `limits`.
    pub fn allow_input(&mut self, modality: Modality, limits: ModalityLimits) {
        self.input.insert(modality, limits);
    }

    /// Produces `modality` on output.
    pub fn allow_output(&mut self, modality: Modality) {
        self.output.insert(modality);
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

/// How hard the model should reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ReasoningEffort {
    /// The least effort the model offers.
    Minimal,
    /// A low effort level.
    Low,
    /// A medium effort level.
    Medium,
    /// A high effort level.
    High,
    /// An extended high effort, above [`Self::High`], where the model offers it.
    #[serde(rename = "xhigh")]
    XHigh,
    /// The greatest effort a model offers.
    Max,
}

/// A reasoning request in neutral terms. The host resolves it against the
/// per-model capability data; an unsupported request is a typed error, never a
/// silent downgrade.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case", tag = "mode", content = "value")]
#[non_exhaustive]
pub enum ReasoningRequest {
    /// No reasoning.
    Disabled,
    /// Whatever the model decides.
    #[default]
    Automatic,
    /// A named effort level.
    Effort(ReasoningEffort),
    /// A cap on reasoning tokens.
    Budget(u32),
}

/// What a model's reasoning supports.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Reasoning {
    /// Whether the model reasons at all.
    pub supported: bool,
    /// Whether the host may turn reasoning off.
    pub can_disable: bool,
    /// The effort levels the model accepts.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub efforts: BTreeSet<ReasoningEffort>,
    /// Whether the model accepts a reasoning token budget.
    pub supports_budget: bool,
    /// The largest budget the model accepts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_budget: Option<u32>,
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

/// Whether and how the model caches prompt prefixes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CacheMode {
    /// No caching.
    #[default]
    None,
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
