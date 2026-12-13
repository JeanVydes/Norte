//! Request checks that enforce a declared capability descriptor.
use norte_types::ParameterSupport;

use super::GenerationCapabilities;
use crate::capability::{Feature, ReasoningRequest, StructuredOutputMode, ToolKind};
use crate::error::{Error, Result};
use crate::id::ModelRef;
use crate::model::{GenerationParams, MAX_TOP_LOGPROBS, ToolChoice};
use crate::tool::ToolSpec;

impl GenerationCapabilities {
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
