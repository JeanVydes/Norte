//! What a model can do: the descriptor a host declares and its builder.

use super::{
    BTreeSet, CacheMechanism, Deserialize, Error, Feature, GenerationCapabilitiesBuilder,
    GenerationParams, GenerationSupport, MAX_TOP_LOGPROBS, ModalityCapabilities, ModelRef,
    ParameterSupport, Reasoning, ReasoningRequest, Result, Serialize, StreamingGranularity,
    StructuredOutputMode, ToolKind, ToolSpec,
};
use crate::model::ToolChoice;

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
        self.reasoning.validate()
    }

    /// Whether the model accepts a tool kind.
    #[must_use]
    pub fn supports(&self, kind: ToolKind) -> bool {
        self.tool_kinds.contains(&kind)
    }

    /// Whether the model declares a feature.
    #[must_use]
    pub fn supports_feature(&self, feature: Feature) -> bool {
        self.features.contains(&feature)
    }

    /// Fails unless the model supports the requested reasoning mode.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] when the request cannot be honored.
    pub fn check_reasoning(&self, model: &ModelRef, request: ReasoningRequest) -> Result<()> {
        let reasoning = self.reasoning();
        match request {
            ReasoningRequest::Disabled => {
                if reasoning.supported() && !reasoning.can_disable() {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: "disabling reasoning".to_owned(),
                    });
                }
            }
            ReasoningRequest::Automatic => {}
            ReasoningRequest::Effort(effort) => {
                if !reasoning.supported() || !reasoning.efforts().contains(&effort) {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!("reasoning effort {effort:?}"),
                    });
                }
            }
            ReasoningRequest::Budget(budget) => {
                if !reasoning.supported() || !reasoning.supports_budget() {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: "a reasoning token budget".to_owned(),
                    });
                }
                if reasoning.max_budget().is_some_and(|max| budget > max) {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!(
                            "a reasoning budget above {}",
                            reasoning.max_budget().unwrap_or(0)
                        ),
                    });
                }
            }
        }
        Ok(())
    }

    /// Fails when the model cannot accept one of the offered tool kinds.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] for an unsupported tool kind.
    pub fn check_tools(&self, model: &ModelRef, tools: &[ToolSpec]) -> Result<()> {
        for tool in tools {
            if !self.supports(tool.kind) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("tool kind {:?} ({})", tool.kind, tool.name),
                });
            }
        }
        Ok(())
    }

    /// Fails when the tool choice of a turn cannot be honoured.
    ///
    /// These are invariants of the request, not of a wire: a wire may spell a
    /// forced choice differently, but no wire can force a tool that was not
    /// declared, or force one at all when it has none.
    ///
    /// # Errors
    ///
    /// Returns a capability error for a forced choice the model does not
    /// declare or a tool that was not declared, and an input error for
    /// `required` with no tools at all.
    pub fn check_tool_choice(
        &self,
        model: &ModelRef,
        tools: &[ToolSpec],
        choice: Option<&ToolChoice>,
    ) -> Result<()> {
        let Some(choice) = choice else {
            return Ok(());
        };
        match choice {
            ToolChoice::Tool(name) => {
                if !tools.iter().any(|tool| tool.name == *name) {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!("tool choice `{name}` is not a declared tool"),
                    });
                }
                if !self.supports_feature(Feature::ForcedToolChoice) {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: "forcing one tool by name".to_owned(),
                    });
                }
            }
            ToolChoice::Required => {
                if tools.is_empty() {
                    return Err(Error::InvalidInput(
                        "a required tool choice needs at least one tool".to_owned(),
                    ));
                }
                if !self.supports_feature(Feature::ForcedToolChoice) {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: "requiring a tool call".to_owned(),
                    });
                }
            }
            // Auto and None ask for nothing the model has to be able to do,
            // and this enum is exhaustive: a new variant is a compile error
            // here, not a silently allowed choice.
            ToolChoice::Auto | ToolChoice::None => {}
        }
        Ok(())
    }

    /// Fails when the model cannot honor a generation parameter the turn asks
    /// for. Parameter values are validated before feature support is checked.
    ///
    /// # Errors
    ///
    /// Returns a capability error for unsupported features and an input or
    /// limit error for invalid parameter values.
    pub fn check_generation(&self, model: &ModelRef, params: &GenerationParams) -> Result<()> {
        params.validate()?;
        for param in params.requested_params() {
            match self.generation.support(param) {
                ParameterSupport::Supported => {}
                ParameterSupport::Unsupported => {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!("generation parameter {param:?}"),
                    });
                }
                ParameterSupport::Unknown => {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!("generation parameter {param:?} has unknown support"),
                    });
                }
            }
        }
        if params.output_schema.is_some()
            && !self
                .structured_output
                .contains(&StructuredOutputMode::JsonSchema)
            && !self
                .structured_output
                .contains(&StructuredOutputMode::StrictSchema)
        {
            return Err(Error::Capability {
                model: model.clone(),
                feature: "structured output with a JSON schema".to_owned(),
            });
        }
        // The declared ceiling is a limit, not a capability: a request above it
        // is refused here, before any wire sees the number.
        if let (Some(max), Some(asked)) = (self.max_output, params.max_output_tokens) {
            if asked > max {
                return Err(Error::LimitExceeded {
                    what: "max_output_tokens".to_owned(),
                    limit: usize::try_from(max).unwrap_or(usize::MAX),
                });
            }
        }
        let Some(top) = params.logprobs else {
            return Ok(());
        };
        if top > MAX_TOP_LOGPROBS {
            return Err(Error::LimitExceeded {
                what: "logprobs".to_owned(),
                limit: usize::from(MAX_TOP_LOGPROBS),
            });
        }
        if !self.supports_feature(Feature::Logprobs) {
            return Err(Error::Capability {
                model: model.clone(),
                feature: "log probabilities".to_owned(),
            });
        }
        Ok(())
    }
}
