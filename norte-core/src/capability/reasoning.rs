//! Typed support and request values for model reasoning.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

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
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[non_exhaustive]
pub struct Reasoning {
    supported: bool,
    can_disable: bool,
    efforts: BTreeSet<ReasoningEffort>,
    /// Effort applied when a request leaves the choice unspecified.
    default_effort: Option<ReasoningEffort>,
    supports_budget: bool,
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    max_budget: Option<u32>,
}

impl Reasoning {
    /// Starts a builder for a validated reasoning support declaration.
    #[must_use]
    pub fn builder() -> ReasoningBuilder {
        ReasoningBuilder::default()
    }

    /// Whether the model supports reasoning.
    #[must_use]
    pub const fn supported(&self) -> bool {
        self.supported
    }

    /// Effort applied when a request leaves the choice unspecified.
    #[must_use]
    pub const fn default_effort(&self) -> Option<ReasoningEffort> {
        self.default_effort
    }

    /// Whether the host can turn reasoning off for a request.
    #[must_use]
    pub const fn can_disable(&self) -> bool {
        self.can_disable
    }

    /// Reasoning effort levels accepted by the model.
    #[must_use]
    pub fn efforts(&self) -> &BTreeSet<ReasoningEffort> {
        &self.efforts
    }

    /// Whether the model accepts an explicit reasoning token budget.
    #[must_use]
    pub const fn supports_budget(&self) -> bool {
        self.supports_budget
    }

    /// Largest accepted reasoning token budget, when known.
    #[must_use]
    pub const fn max_budget(&self) -> Option<u32> {
        self.max_budget
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if !self.supported
            && (self.can_disable
                || !self.efforts.is_empty()
                || self.default_effort.is_some()
                || self.supports_budget
                || self.max_budget.is_some())
        {
            return Err(Error::InvalidInput(
                "reasoning details require reasoning support".into(),
            ));
        }
        if let Some(default) = self.default_effort {
            if !self.efforts.is_empty() && !self.efforts.contains(&default) {
                return Err(Error::InvalidInput(
                    "reasoning default effort must be a supported effort".into(),
                ));
            }
        }
        if self.max_budget == Some(0) {
            return Err(Error::InvalidInput(
                "reasoning max_budget must be greater than zero".into(),
            ));
        }
        if self.max_budget.is_some() && !self.supports_budget {
            return Err(Error::InvalidInput(
                "reasoning max_budget requires budget support".into(),
            ));
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for Reasoning {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Descriptor {
            #[serde(default)]
            supported: bool,
            #[serde(default)]
            can_disable: bool,
            #[serde(default)]
            efforts: BTreeSet<ReasoningEffort>,
            #[serde(default)]
            default_effort: Option<ReasoningEffort>,
            #[serde(default)]
            supports_budget: bool,
            #[serde(default)]
            max_budget: Option<u32>,
        }

        let value = Descriptor::deserialize(deserializer)?;
        let reasoning = Self {
            supported: value.supported,
            can_disable: value.can_disable,
            efforts: value.efforts,
            default_effort: value.default_effort,
            supports_budget: value.supports_budget,
            max_budget: value.max_budget,
        };
        reasoning.validate().map_err(serde::de::Error::custom)?;
        Ok(reasoning)
    }
}

/// Builder for the validated support a model declares for reasoning.
#[derive(Clone, Debug, Default)]
pub struct ReasoningBuilder {
    reasoning: Reasoning,
}

impl ReasoningBuilder {
    /// Sets whether the model supports reasoning.
    #[must_use]
    pub fn supported(mut self, supported: bool) -> Self {
        self.reasoning.supported = supported;
        self
    }

    /// Sets whether requests may disable reasoning.
    #[must_use]
    pub fn can_disable(mut self, can_disable: bool) -> Self {
        self.reasoning.can_disable = can_disable;
        self
    }

    /// Adds one supported effort level.
    #[must_use]
    pub fn effort(mut self, effort: ReasoningEffort) -> Self {
        self.reasoning.efforts.insert(effort);
        self
    }

    /// Adds each supported effort level.
    #[must_use]
    pub fn efforts(mut self, efforts: impl IntoIterator<Item = ReasoningEffort>) -> Self {
        self.reasoning.efforts.extend(efforts);
        self
    }

    /// Sets the effort applied when a request leaves the choice unspecified.
    #[must_use]
    pub fn default_effort(mut self, effort: ReasoningEffort) -> Self {
        self.reasoning.default_effort = Some(effort);
        self
    }

    /// Sets whether requests may provide an explicit reasoning budget.
    #[must_use]
    pub fn supports_budget(mut self, supports_budget: bool) -> Self {
        self.reasoning.supports_budget = supports_budget;
        self
    }

    /// Sets the largest accepted reasoning token budget.
    #[must_use]
    pub fn max_budget(mut self, max_budget: u32) -> Self {
        self.reasoning.max_budget = Some(max_budget);
        self
    }

    /// Validates and builds the reasoning declaration.
    ///
    /// # Errors
    ///
    /// Returns an error when reasoning settings contradict one another, such
    /// as a maximum budget without budget support.
    pub fn build(self) -> Result<Reasoning> {
        self.reasoning.validate()?;
        Ok(self.reasoning)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasoning_default_effort_requires_support_and_membership() {
        assert!(
            Reasoning::builder()
                .default_effort(ReasoningEffort::High)
                .build()
                .is_err()
        );
        assert!(
            Reasoning::builder()
                .supported(true)
                .efforts([ReasoningEffort::Low])
                .default_effort(ReasoningEffort::High)
                .build()
                .is_err()
        );
        let reasoning = Reasoning::builder()
            .supported(true)
            .efforts([ReasoningEffort::Low, ReasoningEffort::High])
            .default_effort(ReasoningEffort::High)
            .build()
            .expect("valid default");
        assert_eq!(reasoning.default_effort(), Some(ReasoningEffort::High));
    }
}
