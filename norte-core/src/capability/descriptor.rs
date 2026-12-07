//! What a model can do: the descriptor a host declares and its builder.

use super::{
    BTreeMap, BTreeSet, CacheMode, CapabilitiesBuilder, Deserialize, Error, Feature,
    GenerationParams, GenerationSupport, MAX_TOP_LOGPROBS, Modality, ModalityCapabilities,
    ModelRef, ModelRequest, ParameterSupport, Part, Reasoning, ReasoningRequest, Result, Serialize,
    StreamingGranularity, StructuredOutputMode, ToolKind, ToolSpec,
};
use crate::model::ToolChoice;

/// What a model can do. The host fills this in from whatever source it trusts
/// (a JSON file, an endpoint, provider docs); the engine only asks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Capabilities {
    /// What the model accepts and produces, with the host's limits.
    pub modalities: ModalityCapabilities,
    /// Known generation parameters; an incomplete list leaves others unknown.
    #[serde(default)]
    pub generation: GenerationSupport,
    /// What the model's reasoning supports.
    #[serde(default)]
    pub reasoning: Reasoning,
    /// The tool kinds the model accepts.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tool_kinds: BTreeSet<ToolKind>,
    /// The independent features the model declares.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub features: BTreeSet<Feature>,
    /// How finely the model streams, when it does.
    pub streaming: Option<StreamingGranularity>,
    /// The structured-output modes the model can produce.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub structured_output: BTreeSet<StructuredOutputMode>,
    /// Whether and how the model caches prompt prefixes.
    pub cache: CacheMode,
    /// The context window in tokens, where known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_context: Option<u64>,
    /// The largest answer in tokens, where known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output: Option<u64>,
}

impl Capabilities {
    /// Starts a fluent, fully typed builder.
    ///
    /// Every setter takes a closed enum or a typed value, never a string, so a
    /// descriptor is built by name instead of by string or field position.
    #[must_use]
    pub fn builder() -> CapabilitiesBuilder {
        CapabilitiesBuilder::default()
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
        let reasoning = &self.reasoning;
        match request {
            ReasoningRequest::Disabled => {
                if reasoning.supported && !reasoning.can_disable {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: "disabling reasoning".to_owned(),
                    });
                }
            }
            ReasoningRequest::Automatic => {}
            ReasoningRequest::Effort(effort) => {
                if !reasoning.supported || !reasoning.efforts.contains(&effort) {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!("reasoning effort {effort:?}"),
                    });
                }
            }
            ReasoningRequest::Budget(budget) => {
                if !reasoning.supported || !reasoning.supports_budget {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: "a reasoning token budget".to_owned(),
                    });
                }
                if reasoning.max_budget.is_some_and(|max| budget > max) {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!(
                            "a reasoning budget above {}",
                            reasoning.max_budget.unwrap_or(0)
                        ),
                    });
                }
            }
        }
        Ok(())
    }

    /// Validates the effective request before passing it to the wire adapter.
    ///
    /// # Errors
    ///
    /// Returns an error if a requested feature, parameter value, or part is unsupported.
    pub fn check_request(&self, model: &ModelRef, request: &ModelRequest) -> Result<()> {
        self.check_reasoning(model, request.reasoning)?;
        self.check_generation(model, &request.params)?;
        self.check_tools(model, &request.tools)?;
        self.check_tool_choice(model, &request.tools, request.params.tool_choice.as_ref())?;
        self.check_part_iter(model, request.messages.iter().flat_map(|msg| &msg.parts))
    }

    /// Enforces the host-configured limits for every part. Without configured
    /// limits nothing is rejected, which is the model-agnostic default.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Capability`] for an unsupported modality, an unaccepted
    /// MIME type, an oversized payload, or too many parts of one modality.
    pub fn check_parts(&self, model: &ModelRef, parts: &[Part]) -> Result<()> {
        self.check_part_iter(model, parts)
    }

    fn check_part_iter<'a>(
        &self,
        model: &ModelRef,
        parts: impl IntoIterator<Item = &'a Part>,
    ) -> Result<()> {
        let mut counts: BTreeMap<Modality, u32> = BTreeMap::new();
        for part in parts {
            let Part::Media(media) = part else {
                continue;
            };
            let modality = Modality::from(media.kind);
            let Some(limits) = self.modalities.limits(modality) else {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("input modality {modality:?}"),
                });
            };
            if !limits.accepts_mime(&media.mime) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("MIME type {}", media.mime),
                });
            }
            if let Some(max_bytes) = limits.max_bytes {
                let bytes = media.inline_len() as u64;
                if bytes > max_bytes {
                    return Err(Error::Capability {
                        model: model.clone(),
                        feature: format!("{modality:?} larger than {max_bytes} bytes"),
                    });
                }
            }
            let count = counts.entry(modality).or_insert(0);
            *count = count.saturating_add(1);
            if limits.max_count.is_some_and(|max| *count > max) {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("more than {count} {modality:?} parts"),
                });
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
            if self.generation.support(param) == ParameterSupport::Unsupported {
                return Err(Error::Capability {
                    model: model.clone(),
                    feature: format!("generation parameter {param:?}"),
                });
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
