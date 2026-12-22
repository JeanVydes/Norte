//! Building a capability descriptor field by field.

use norte_types::GenerationSupport;

use super::{
    CacheMechanism, Feature, GenerationCapabilities, Modality, ModalityLimits, Reasoning,
    StreamingGranularity, StructuredOutputMode, ToolKind,
};

/// Fluent, fully typed constructor for [`GenerationCapabilities`], started by
/// [`GenerationCapabilities::builder`].
#[derive(Debug, Default)]
pub struct GenerationCapabilitiesBuilder {
    capabilities: GenerationCapabilities,
}

impl GenerationCapabilitiesBuilder {
    /// Accepts `modality` as an input modality with no extra limits.
    #[must_use]
    pub fn input(mut self, modality: Modality) -> Self {
        self.capabilities
            .modalities
            .input
            .entry(modality)
            .or_default();
        self
    }

    /// Accepts `modality` as an input modality under host-supplied limits.
    #[must_use]
    pub fn input_limits(mut self, modality: Modality, limits: ModalityLimits) -> Self {
        self.capabilities.modalities.input.insert(modality, limits);
        self
    }

    /// Produces `modality` as an output modality.
    #[must_use]
    pub fn output(mut self, modality: Modality) -> Self {
        self.capabilities.modalities.output.insert(modality);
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
    pub fn cache_mechanism(mut self, mechanism: CacheMechanism) -> Self {
        self.capabilities.cache.insert(mechanism);
        self
    }

    /// Adds each supported prompt-cache mechanism.
    #[must_use]
    pub fn cache_mechanisms(
        mut self,
        mechanisms: impl IntoIterator<Item = CacheMechanism>,
    ) -> Self {
        self.capabilities.cache.extend(mechanisms);
        self
    }

    /// Sets the maximum context window in tokens.
    #[must_use]
    pub fn max_context(mut self, tokens: u64) -> Self {
        self.capabilities.max_context = Some(tokens);
        self
    }

    /// Sets the maximum input prompt length in tokens.
    #[must_use]
    pub fn max_input(mut self, tokens: u64) -> Self {
        self.capabilities.max_input = Some(tokens);
        self
    }

    /// Sets the maximum output in tokens.
    #[must_use]
    pub fn max_output(mut self, tokens: u64) -> Self {
        self.capabilities.max_output = Some(tokens);
        self
    }

    /// Sets the smallest explicit output allowance accepted, in tokens.
    #[must_use]
    pub fn min_output(mut self, tokens: u64) -> Self {
        self.capabilities.min_output = Some(tokens);
        self
    }

    /// Sets the maximum explicit prompt-cache breakpoints supported per request.
    #[must_use]
    pub fn max_cache_breakpoints(mut self, count: u8) -> Self {
        self.capabilities.max_cache_breakpoints = Some(count);
        self
    }

    /// Finishes the descriptor.
    ///
    /// # Errors
    ///
    /// Returns an error when a configured limit is zero or the reasoning
    /// descriptor is inconsistent.
    pub fn build(self) -> crate::Result<GenerationCapabilities> {
        self.capabilities.validate()?;
        Ok(self.capabilities)
    }
}
