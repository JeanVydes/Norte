//! Closed sets describing model features and streaming.
use serde::{Deserialize, Serialize};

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
    /// The model accepts a stable prompt-cache routing key (`cache_key`).
    PromptCacheKey,
    /// Reasoning tokens count toward `max_output` rather than a separate budget.
    OutputIncludesReasoning,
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
