//! What a model can do: the descriptor a host declares and its builder.

use std::collections::BTreeSet;

use norte_types::GenerationSupport;
use serde::{Deserialize, Serialize};

use super::{
    CacheMechanism, Feature, GenerationCapabilitiesBuilder, ModalityCapabilities, Reasoning,
    StreamingGranularity, StructuredOutputMode, ToolKind,
};
use crate::error::{Error, Result};

mod checks;

/// What a model can do. The host fills this in from whatever source it trusts
/// (a JSON file, an endpoint, provider docs); the engine only asks.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[non_exhaustive]
pub struct GenerationCapabilities {
    /// What the model accepts and produces, with the host's limits.
    pub(super) modalities: ModalityCapabilities,
    /// Known generation parameters; an incomplete list leaves others unknown.
    pub(super) generation: GenerationSupport,
    /// What the model's reasoning supports.
    pub(super) reasoning: Reasoning,
    /// The tool kinds the model accepts.
    pub(super) tool_kinds: BTreeSet<ToolKind>,
    /// The independent features the model declares.
    pub(super) features: BTreeSet<Feature>,
    /// How finely the model streams, when it does.
    pub(super) streaming: Option<StreamingGranularity>,
    /// The structured-output modes the model can produce.
    pub(super) structured_output: BTreeSet<StructuredOutputMode>,
    /// Whether and how the model caches prompt prefixes.
    pub(super) cache: BTreeSet<CacheMechanism>,
    /// The context window in tokens, where known.
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub(super) max_context: Option<u64>,
    /// The largest answer in tokens, where known.
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub(super) max_output: Option<u64>,
    /// The smallest explicit output allowance the service accepts, where known.
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub(super) min_output: Option<u64>,
}

impl<'de> Deserialize<'de> for GenerationCapabilities {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Descriptor {
            #[serde(default)]
            modalities: ModalityCapabilities,
            #[serde(default)]
            generation: GenerationSupport,
            #[serde(default)]
            reasoning: Reasoning,
            #[serde(default)]
            tool_kinds: BTreeSet<ToolKind>,
            #[serde(default)]
            features: BTreeSet<Feature>,
            #[serde(default)]
            streaming: Option<StreamingGranularity>,
            #[serde(default)]
            structured_output: BTreeSet<StructuredOutputMode>,
            #[serde(default)]
            cache: BTreeSet<CacheMechanism>,
            #[serde(default)]
            max_context: Option<u64>,
            #[serde(default)]
            max_output: Option<u64>,
            #[serde(default)]
            min_output: Option<u64>,
        }

        let value = Descriptor::deserialize(deserializer)?;
        let capabilities = Self {
            modalities: value.modalities,
            generation: value.generation,
            reasoning: value.reasoning,
            tool_kinds: value.tool_kinds,
            features: value.features,
            streaming: value.streaming,
            structured_output: value.structured_output,
            cache: value.cache,
            max_context: value.max_context,
            max_output: value.max_output,
            min_output: value.min_output,
        };
        capabilities.validate().map_err(serde::de::Error::custom)?;
        Ok(capabilities)
    }
}

impl GenerationCapabilities {
    /// Starts a fluent, fully typed builder.
    ///
    /// Every setter takes a closed enum or a typed value, never a string, so a
    /// descriptor is built by name instead of by string or field position.
    #[must_use]
    pub fn builder() -> GenerationCapabilitiesBuilder {
        GenerationCapabilitiesBuilder::default()
    }

    /// Modalities this model accepts and produces.
    #[must_use]
    pub fn modalities(&self) -> &ModalityCapabilities {
        &self.modalities
    }

    /// Known generation-parameter support.
    #[must_use]
    pub fn generation(&self) -> &GenerationSupport {
        &self.generation
    }

    /// What the model's reasoning supports.
    #[must_use]
    pub fn reasoning(&self) -> &Reasoning {
        &self.reasoning
    }

    /// Tool kinds accepted by the model.
    #[must_use]
    pub fn tool_kinds(&self) -> &BTreeSet<ToolKind> {
        &self.tool_kinds
    }

    /// Independent features declared for the model.
    #[must_use]
    pub fn features(&self) -> &BTreeSet<Feature> {
        &self.features
    }

    /// Streaming granularity, when known.
    #[must_use]
    pub const fn streaming(&self) -> Option<StreamingGranularity> {
        self.streaming
    }

    /// Structured-output modes supported by the model.
    #[must_use]
    pub fn structured_output(&self) -> &BTreeSet<StructuredOutputMode> {
        &self.structured_output
    }

    /// Prompt-cache mechanisms known to be available.
    #[must_use]
    pub fn cache_mechanisms(&self) -> &BTreeSet<CacheMechanism> {
        &self.cache
    }

    /// Maximum context window, in tokens, when known.
    #[must_use]
    pub const fn max_context(&self) -> Option<u64> {
        self.max_context
    }

    /// Maximum output length, in tokens, when known.
    #[must_use]
    pub const fn max_output(&self) -> Option<u64> {
        self.max_output
    }

    /// Smallest explicit output allowance accepted, in tokens, where known.
    #[must_use]
    pub const fn min_output(&self) -> Option<u64> {
        self.min_output
    }

    /// Whether an explicit output allowance satisfies the known minimum.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] when the request sets an allowance below
    /// the declared minimum; omitting the allowance asks the service default.
    pub fn validate_request(&self, request: &crate::ModelRequest) -> Result<()> {
        if let (Some(minimum), Some(requested)) =
            (self.min_output, request.params.max_output_tokens)
        {
            if requested < minimum {
                return Err(Error::Capability {
                    model: request.model.clone(),
                    feature: format!("an output allowance of at least {minimum} tokens"),
                });
            }
        }
        Ok(())
    }

    pub(super) fn validate(&self) -> Result<()> {
        if self.max_context == Some(0) {
            return Err(Error::InvalidInput(
                "max_context must be greater than zero".into(),
            ));
        }
        if self.max_output == Some(0) {
            return Err(Error::InvalidInput(
                "max_output must be greater than zero".into(),
            ));
        }
        if self.min_output == Some(0) {
            return Err(Error::InvalidInput(
                "min_output must be greater than zero".into(),
            ));
        }
        if let (Some(minimum), Some(maximum)) = (self.min_output, self.max_output) {
            if minimum > maximum {
                return Err(Error::InvalidInput(
                    "min_output must not exceed max_output".into(),
                ));
            }
        }
        self.reasoning.validate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_minimum_is_validated_and_enforced_per_request() {
        let capabilities = GenerationCapabilities::builder()
            .min_output(128)
            .max_output(1024)
            .build()
            .expect("valid limits");
        let model = crate::ModelRef::new(
            "openai".parse().expect("provider"),
            "gpt-5".parse().expect("model"),
        );
        let mut request = crate::ModelRequest::new(model, vec![crate::Message::user("hi")]);
        request.params.max_output_tokens = Some(64);
        let error = capabilities
            .validate_request(&request)
            .expect_err("below minimum");
        assert!(
            matches!(error, crate::Error::Capability { .. }),
            "{error:?}"
        );
        request.params.max_output_tokens = Some(128);
        capabilities.validate_request(&request).expect("at minimum");
        request.params.max_output_tokens = None;
        capabilities.validate_request(&request).expect("omitted");
        assert!(
            GenerationCapabilities::builder()
                .min_output(2048)
                .max_output(1024)
                .build()
                .is_err()
        );
        assert!(
            GenerationCapabilities::builder()
                .min_output(0)
                .build()
                .is_err()
        );
    }
}
