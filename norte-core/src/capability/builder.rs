//! Building a capability descriptor field by field.

use super::{
    CacheMode, Capabilities, Feature, GenerationSupport, Modality, ModalityLimits, Reasoning,
    StreamingGranularity, StructuredOutputMode, ToolKind,
};

/// Fluent, fully typed constructor for [`Capabilities`], started by
/// [`Capabilities::builder`].
#[derive(Debug, Default)]
pub struct CapabilitiesBuilder {
    capabilities: Capabilities,
}

impl CapabilitiesBuilder {
    /// Accepts `modality` as an input modality with no extra limits.
    #[must_use]
    pub fn input(mut self, modality: Modality) -> Self {
        self.capabilities
            .modalities
            .allow_input(modality, ModalityLimits::default());
        self
    }

    /// Accepts `modality` as an input modality under host-supplied limits.
    #[must_use]
    pub fn input_limits(mut self, modality: Modality, limits: ModalityLimits) -> Self {
        self.capabilities.modalities.allow_input(modality, limits);
        self
    }

    /// Produces `modality` as an output modality.
    #[must_use]
    pub fn output(mut self, modality: Modality) -> Self {
        self.capabilities.modalities.allow_output(modality);
        self
    }

    /// Sets the model's known generation parameter support.
    #[must_use]
    pub fn generation(mut self, generation: GenerationSupport) -> Self {
        self.capabilities.generation = generation;
        self
    }

    /// Sets the reasoning descriptor.
    #[must_use]
    pub fn reasoning(mut self, reasoning: Reasoning) -> Self {
        self.capabilities.reasoning = reasoning;
        self
    }

    /// Adds one accepted tool kind.
    #[must_use]
    pub fn tool_kind(mut self, kind: ToolKind) -> Self {
        self.capabilities.tool_kinds.insert(kind);
        self
    }

    /// Adds several accepted tool kinds.
    #[must_use]
    pub fn tool_kinds(mut self, kinds: impl IntoIterator<Item = ToolKind>) -> Self {
        self.capabilities.tool_kinds.extend(kinds);
        self
    }

    /// Adds one supported feature flag.
    #[must_use]
    pub fn feature(mut self, feature: Feature) -> Self {
        self.capabilities.features.insert(feature);
        self
    }

    /// Adds several supported feature flags.
    #[must_use]
    pub fn features(mut self, features: impl IntoIterator<Item = Feature>) -> Self {
        self.capabilities.features.extend(features);
        self
    }

    /// Sets the streaming granularity.
    #[must_use]
    pub fn streaming(mut self, granularity: StreamingGranularity) -> Self {
        self.capabilities.streaming = Some(granularity);
        self
    }

    /// Adds one supported structured-output mode.
    #[must_use]
    pub fn structured_output(mut self, mode: StructuredOutputMode) -> Self {
        self.capabilities.structured_output.insert(mode);
        self
    }

    /// Sets the prompt-cache mode.
    #[must_use]
    pub fn cache(mut self, mode: CacheMode) -> Self {
        self.capabilities.cache = mode;
        self
    }

    /// Sets the maximum context window in tokens.
    #[must_use]
    pub fn max_context(mut self, tokens: u64) -> Self {
        self.capabilities.max_context = Some(tokens);
        self
    }

    /// Sets the maximum output in tokens.
    #[must_use]
    pub fn max_output(mut self, tokens: u64) -> Self {
        self.capabilities.max_output = Some(tokens);
        self
    }

    /// Declares an execution mode for one independent inference operation.
    #[must_use]
    pub fn operation(
        mut self,
        operation: crate::operation::InferenceOperation,
        support: crate::operation::OperationSupport,
    ) -> Self {
        let modes = self.capabilities.operations.entry(operation).or_default();
        if !modes.contains(&support) {
            modes.push(support);
        }
        self
    }

    /// Finishes the descriptor.
    #[must_use]
    pub fn build(self) -> Capabilities {
        self.capabilities
    }
}
