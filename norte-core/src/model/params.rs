//! The sampling and output controls every adapter shares, and how two layers
//! of them combine.
use std::collections::BTreeMap;

use crate::error::{Error, Result};
use crate::model::ToolChoice;

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    /// a count above [`MAX_TOP_LOGPROBS`](crate::MAX_TOP_LOGPROBS), and rejects any count when the model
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
