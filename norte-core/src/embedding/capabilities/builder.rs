//! Builder for host-declared embedding capabilities.
use super::super::request::EncodingFormat;
use super::EmbeddingCapabilities;
use crate::capability::{Modality, ModalityCapabilitiesBuilder};
use crate::error::Result;

/// Builder for a validated embedding capability descriptor.
#[derive(Clone, Debug, Default)]
pub struct EmbeddingCapabilitiesBuilder {
    capabilities: EmbeddingCapabilities,
    modalities: ModalityCapabilitiesBuilder,
}

impl EmbeddingCapabilitiesBuilder {
    /// Declares one input modality without extra restrictions.
    #[must_use]
    pub fn input(mut self, modality: Modality) -> Self {
        self.modalities = self.modalities.input(modality);
        self
    }

    /// Declares one input modality with host-defined limits.
    #[must_use]
    pub fn input_limits(mut self, modality: Modality, limits: crate::ModalityLimits) -> Self {
        self.modalities = self.modalities.input_limits(modality, limits);
        self
    }

    /// Sets the fixed output width, where known.
    #[must_use]
    pub fn dimensions(mut self, dimensions: u32) -> Self {
        self.capabilities.dimensions = Some(dimensions);
        self
    }

    /// Declares that request-specific output widths are accepted.
    #[must_use]
    pub fn supports_dimensions(mut self, supported: bool) -> Self {
        self.capabilities.supports_dimensions = supported;
        self
    }

    /// Sets the maximum number of inputs in one request.
    #[must_use]
    pub fn max_batch(mut self, maximum: u32) -> Self {
        self.capabilities.max_batch = Some(maximum);
        self
    }

    /// Sets the maximum input token length, where known.
    #[must_use]
    pub fn max_input_tokens(mut self, maximum: u64) -> Self {
        self.capabilities.max_input_tokens = Some(maximum);
        self
    }

    /// Adds one non-default encoding accepted by the wire.
    #[must_use]
    pub fn encoding_format(mut self, format: EncodingFormat) -> Self {
        if format != EncodingFormat::Float {
            self.capabilities.encoding_formats.insert(format);
        }
        self
    }

    /// Adds every supplied non-default encoding.
    #[must_use]
    pub fn encoding_formats(mut self, formats: impl IntoIterator<Item = EncodingFormat>) -> Self {
        for format in formats {
            if format != EncodingFormat::Float {
                self.capabilities.encoding_formats.insert(format);
            }
        }
        self
    }

    /// Validates and builds the descriptor.
    ///
    /// # Errors
    ///
    /// Returns an error for zero limits, inconsistent modality constraints, or
    /// an explicit declaration of the implicit `float` encoding.
    pub fn build(mut self) -> Result<EmbeddingCapabilities> {
        self.capabilities.modalities = self.modalities.build();
        self.capabilities
            .validate()
            .map_err(|error| crate::Error::InvalidInput(error.into()))?;
        Ok(self.capabilities)
    }
}
