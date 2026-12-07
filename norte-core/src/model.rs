use std::collections::BTreeMap;
use std::pin::Pin;

use futures_core::Stream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capability::{Capabilities, ReasoningRequest};
use crate::domain::continuity::{ContinuityFragment, ContinuityToken, ReplayDecision};
use crate::domain::message::Message;
use crate::error::{Error, Result};
use crate::id::{ModelRef, ToolName, VendorExtensionKey, WireFamily};
use crate::stream::StreamEvent;
use crate::tool::ToolSpec;

/// The boxed event stream one model call returns.
pub type ModelStream = Pin<Box<dyn Stream<Item = Result<StreamEvent>> + Send + 'static>>;

/// Request extension key carrying the originating session id, so adapters can
/// derive a stable provider cache key without inventing their own identity.
pub const SESSION_EXTENSION: VendorExtensionKey = VendorExtensionKey::Session;

/// Session-metadata key carrying the effective request options of the last turn
/// (FR-EXP-7). This is a convention for hosts that persist turn options;
/// the model port does not manage session metadata.
pub const TURN_OPTIONS_KEY: &str = "norte.turn_options";

/// Session-metadata key carrying the tool results already produced for an
/// assistant message whose remaining calls parked for approval, so resuming
/// does not run those calls a second time (FR-APPR-8). This legacy host
/// convention is not read or maintained by the model port.
pub const PARTIAL_TOOLS_KEY: &str = "norte.partial_tools";

/// The largest `top_logprobs` count the neutral model accepts. Every supported
/// wire family caps the count at 20.
pub const MAX_TOP_LOGPROBS: u8 = 20;

/// How a model may use the tools of a turn.
///
/// The neutral vocabulary the four wires share: a vendor that cannot express
/// one variant rejects it with a capability error instead of guessing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode", content = "tool")]
#[non_exhaustive]
pub enum ToolChoice {
    /// The model decides whether to call a tool.
    Auto,
    /// The model must not call a tool.
    None,
    /// The model must call one of the tools it was given.
    Required,
    /// The model must call this tool.
    Tool(ToolName),
}

/// Sampling and output controls shared by every adapter.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GenerationParams {
    /// Sampling temperature: lower values repeat more, higher values vary more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Nucleus-sampling mass, in `(0, 1]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    /// Keeps only the `n` most probable tokens at each step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    /// Discards the least likely tokens before sampling, as a mass in `(0, 1]`.
    ///
    /// A vendor knob (`OpenAI`-compatible gateways) with no native `OpenAI`
    /// equivalent; the adapter emits it only because a host that sets it has
    /// chosen a vendor that accepts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f32>,
    /// Truncates the tail by its ratio to the most likely token (`top-a`).
    ///
    /// `OpenRouter`-flavoured: native `OpenAI` rejects it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_a: Option<f32>,
    /// Penalises tokens already present in the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f32>,
    /// Penalises tokens already present in the prompt or answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f32>,
    /// Penalises repeated tokens, across both streams.
    ///
    /// A vendor knob (`OpenRouter` and compatible gateways); native `OpenAI` has
    /// `frequency_penalty`/`presence_penalty` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repetition_penalty: Option<f32>,
    /// Per-token bias applied before sampling, keyed by token id as a string.
    ///
    /// The `OpenAI` shape (`{"50256": -100}`); `BTreeMap` so the wire is stable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logit_bias: Option<BTreeMap<String, f32>>,
    /// Cap on the tokens one answer may produce.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// Sequences that end generation; the sequence is not part of the answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_sequences: Vec<String>,
    /// Sampling seed, where the vendor honours it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    /// JSON Schema the output must satisfy, when the model supports structured
    /// output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// Token-level log probabilities for this turn: `Some(0)` reports only the
    /// chosen token's probability, `Some(n)` adds up to `n` runner-up tokens,
    /// and `None` keeps probabilities off the wire entirely. The engine rejects
    /// a count above [`MAX_TOP_LOGPROBS`], and rejects any count when the model
    /// does not declare [`Feature::Logprobs`](crate::Feature::Logprobs), before
    /// the request is built (FR-LP-1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logprobs: Option<u8>,
    /// How the model may use the tools it was given, where the vendor lets the
    /// host constrain it. `None` leaves the vendor's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    /// Whether the model may emit several tool calls in one turn, where the
    /// vendor lets the host turn that off. `None` leaves the vendor's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disable_parallel_tool_use: Option<bool>,
}

impl GenerationParams {
    /// Lists the neutral parameter values present in this request.
    pub fn requested_params(&self) -> impl Iterator<Item = norte_types::SupportedParam> {
        use norte_types::SupportedParam;
        [
            (SupportedParam::Temperature, self.temperature.is_some()),
            (SupportedParam::TopP, self.top_p.is_some()),
            (SupportedParam::TopK, self.top_k.is_some()),
            (SupportedParam::MinP, self.min_p.is_some()),
            (SupportedParam::TopA, self.top_a.is_some()),
            (
                SupportedParam::FrequencyPenalty,
                self.frequency_penalty.is_some(),
            ),
            (
                SupportedParam::PresencePenalty,
                self.presence_penalty.is_some(),
            ),
            (
                SupportedParam::RepetitionPenalty,
                self.repetition_penalty.is_some(),
            ),
            (
                SupportedParam::MaxOutputTokens,
                self.max_output_tokens.is_some(),
            ),
            (
                SupportedParam::StopSequences,
                !self.stop_sequences.is_empty(),
            ),
            (SupportedParam::Seed, self.seed.is_some()),
        ]
        .into_iter()
        .filter_map(|(param, present)| present.then_some(param))
    }

    /// Checks values that are invalid independently of a provider's supported
    /// parameter ranges.
    ///
    /// Provider-specific ranges remain the adapter's responsibility; this
    /// method rejects non-finite numbers and universally invalid sampling
    /// bounds before values reach JSON serialization.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] for a non-finite number or an invalid
    /// probability/count bound.
    pub fn validate(&self) -> Result<()> {
        let finite = [
            ("temperature", self.temperature),
            ("top_p", self.top_p),
            ("min_p", self.min_p),
            ("top_a", self.top_a),
            ("frequency_penalty", self.frequency_penalty),
            ("presence_penalty", self.presence_penalty),
            ("repetition_penalty", self.repetition_penalty),
        ];
        for (name, value) in finite {
            if value.is_some_and(|value| !value.is_finite()) {
                return Err(Error::InvalidInput(format!(
                    "generation parameter `{name}` must be finite"
                )));
            }
        }
        for (name, value) in [("top_p", self.top_p), ("min_p", self.min_p)] {
            if value.is_some_and(|value| !(0.0..=1.0).contains(&value) || value == 0.0) {
                return Err(Error::InvalidInput(format!(
                    "generation parameter `{name}` must be in (0, 1]"
                )));
            }
        }
        if self.temperature.is_some_and(|value| value < 0.0) {
            return Err(Error::InvalidInput(
                "generation parameter `temperature` must be non-negative".to_owned(),
            ));
        }
        if self.top_k == Some(0) {
            return Err(Error::InvalidInput(
                "generation parameter `top_k` must be greater than zero".to_owned(),
            ));
        }
        if self
            .logit_bias
            .as_ref()
            .is_some_and(|bias| bias.values().any(|value| !value.is_finite()))
        {
            return Err(Error::InvalidInput(
                "generation parameter `logit_bias` values must be finite".to_owned(),
            ));
        }
        Ok(())
    }

    /// True when every field is unset, i.e. the parameters change nothing.
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Overlays `self` on `base`: every set field wins, every unset field
    /// inherits from `base` (FR-ENG-7).
    ///
    /// An empty `stop_sequences` means "unset" and therefore inherits; a
    /// non-empty list replaces `base` entirely.
    #[must_use]
    pub fn over(&self, base: &Self) -> Self {
        Self {
            temperature: self.temperature.or(base.temperature),
            top_p: self.top_p.or(base.top_p),
            top_k: self.top_k.or(base.top_k),
            min_p: self.min_p.or(base.min_p),
            top_a: self.top_a.or(base.top_a),
            frequency_penalty: self.frequency_penalty.or(base.frequency_penalty),
            presence_penalty: self.presence_penalty.or(base.presence_penalty),
            repetition_penalty: self.repetition_penalty.or(base.repetition_penalty),
            logit_bias: self.logit_bias.clone().or_else(|| base.logit_bias.clone()),
            max_output_tokens: self.max_output_tokens.or(base.max_output_tokens),
            stop_sequences: if self.stop_sequences.is_empty() {
                base.stop_sequences.clone()
            } else {
                self.stop_sequences.clone()
            },
            seed: self.seed.or(base.seed),
            output_schema: self
                .output_schema
                .clone()
                .or_else(|| base.output_schema.clone()),
            logprobs: self.logprobs.or(base.logprobs),
            tool_choice: self
                .tool_choice
                .clone()
                .or_else(|| base.tool_choice.clone()),
            disable_parallel_tool_use: self
                .disable_parallel_tool_use
                .or(base.disable_parallel_tool_use),
        }
    }
}

/// Per-turn request overrides (FR-ENG-7).
///
/// Layered least-to-most specific — engine defaults ← session defaults ← turn
/// overrides — and merged per field: a field set here replaces that field only;
/// an unset field inherits from the layer below. The effective options are
/// exactly what the adapter receives (FR-ENG-9).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TurnOptions {
    /// Generation-parameter overrides; unset fields inherit.
    #[serde(default, skip_serializing_if = "GenerationParams::is_default")]
    pub params: GenerationParams,
    /// Reasoning override; `None` inherits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningRequest>,
    /// Exposed tool subset by name; `None` exposes every registered tool
    /// (FR-ENG-8). Order is canonicalized at request time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolName>>,
    /// Vendor request extras, keyed `<wire-family>:<field>` (for example
    /// `google.gemini:safetySettings`). The adapter whose wire family matches
    /// splices the field into its request body; a path that collides with
    /// adapter-owned state is a typed capability error (Section 12).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<VendorExtensionKey, Value>,
}

impl TurnOptions {
    /// True when the options change nothing relative to the layer below.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self.params.is_default()
            && self.reasoning.is_none()
            && self.tools.is_none()
            && self.extensions.is_empty()
    }

    /// Overlays `self` on `base`: set fields win, unset fields inherit.
    #[must_use]
    pub fn over(&self, base: &Self) -> Self {
        let mut extensions = base.extensions.clone();
        extensions.extend(self.extensions.clone());
        Self {
            params: self.params.over(&base.params),
            reasoning: self.reasoning.or(base.reasoning),
            tools: self.tools.clone().or_else(|| base.tools.clone()),
            extensions,
        }
    }
}

/// The bound applied by [`crate::StreamAccumulator`] to one unfinished part.
///
/// Event-channel capacity is owned by the consumer because the model port does
/// not create a channel. Adapters and transports may enforce additional wire
/// size limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamLimits {
    /// Maximum bytes held for one unfinished part.
    pub max_part_bytes: usize,
    /// Maximum bytes held across every unfinished part: the budget the
    /// accumulator actually enforces, since a stream of many small parts costs
    /// as much as one big part.
    pub max_total_bytes: usize,
    /// Maximum parts one stream may produce, closed ones included.
    pub max_parts: usize,
    /// Maximum bytes one continuity token may carry. It is its own limit
    /// because a token is opaque vendor state whose size has nothing to do with
    /// the visible text beside it.
    pub max_continuity_bytes: usize,
}

impl Default for StreamLimits {
    fn default() -> Self {
        Self {
            max_part_bytes: 8 * 1024 * 1024,
            max_total_bytes: 32 * 1024 * 1024,
            max_parts: 4096,
            max_continuity_bytes: 1024 * 1024,
        }
    }
}

/// Everything an adapter needs to produce one generation. Messages are the
/// whole conversation, in order; the last one is what the model must answer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelRequest {
    /// The exact model that must answer.
    pub model: ModelRef,
    /// The whole conversation, in order; the last message is what must be
    /// answered.
    pub messages: Vec<Message>,
    /// The tools the model may call, already resolved from the turn's subset.
    pub tools: Vec<ToolSpec>,
    /// The reasoning ask for this request.
    pub reasoning: ReasoningRequest,
    /// The effective generation parameters (FR-ENG-9).
    pub params: GenerationParams,
    /// Limits applied by Norte's stream accumulator. These do not configure
    /// transport frame sizes or host event-channel capacity.
    pub limits: StreamLimits,
    /// Positions (exclusive end indices into `messages`) at which the provider
    /// may place a prompt-cache breakpoint. Deterministic: computed by
    /// reconstruction and unchanged when a new turn is appended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cache_boundaries: Vec<u32>,
    /// Vendor request extras, keyed `<wire-family>:<field>`; the adapter whose
    /// family matches splices them into its body (Section 12).
    pub extensions: BTreeMap<VendorExtensionKey, Value>,
}

impl ModelRequest {
    /// A request for `model` carrying `messages`, everything else at its
    /// default.
    #[must_use]
    pub fn new(model: ModelRef, messages: Vec<Message>) -> Self {
        Self {
            model,
            messages,
            tools: Vec::new(),
            reasoning: ReasoningRequest::default(),
            params: GenerationParams::default(),
            limits: StreamLimits::default(),
            cache_boundaries: Vec::new(),
            extensions: BTreeMap::new(),
        }
    }
}

mod extensions;

pub use extensions::*;

#[cfg(test)]
mod tests;
