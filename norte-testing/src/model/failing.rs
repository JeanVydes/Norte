//! A model whose stream call always fails, for the error paths.
//!
//! It carries the same capabilities as a scripted one, so a test that switches
//! from a working model to it changes only the failure.

use norte_core::{
    ContinuityAdapter, GenerationCapabilities, Model, ModelRef, ModelRequest, ModelStream, Result,
};
use std::time::Duration;

use super::{OpaqueContinuity, text_capabilities};

/// A model that always fails its stream call, for error-path tests.
pub struct FailingModel {
    reference: ModelRef,
    capabilities: GenerationCapabilities,
    continuity: OpaqueContinuity,
    message: String,
}

impl FailingModel {
    /// A model for `reference` whose every stream call fails with `message`.
    #[must_use]
    pub fn new(reference: ModelRef, message: impl Into<String>) -> Self {
        Self {
            reference,
            capabilities: text_capabilities(),
            continuity: OpaqueContinuity,
            message: message.into(),
        }
    }
}

#[async_trait::async_trait]
impl Model for FailingModel {
    fn reference(&self) -> &ModelRef {
        &self.reference
    }

    fn capabilities(&self) -> &GenerationCapabilities {
        &self.capabilities
    }

    fn continuity(&self) -> &dyn ContinuityAdapter {
        &self.continuity
    }

    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream> {
        tokio::time::sleep(Duration::from_millis(1)).await;
        Err(norte_core::Error::Other(self.message.clone()))
    }
}
