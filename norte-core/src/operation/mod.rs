//! Independent inference operations and their host-declared execution contracts.
//!
//! Declaring support does not install an adapter. A host binds a narrow executable
//! port separately; a native operation is never synthesized from text generation.
use std::collections::BTreeMap;

use crate::{Error, ModalityCapabilities, ModelRef, Result};
use serde::{Deserialize, Serialize};

mod check;
pub use check::OperationRequirements;
mod job;
pub use job::JobRef;
pub use norte_types::{ExecutionMode, InferenceOperation, JobAction, JobPhase, OperationTransport};

/// Host-declared execution modes for independent operations on a model.
/// Generation support remains in [`crate::GenerationCapabilities`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct OperationCapabilities {
    /// Explicit options for each operation. Empty or absent means unknown.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub operations: BTreeMap<InferenceOperation, Vec<OperationSupport>>,
}

impl OperationCapabilities {
    /// Starts a builder for independent operation declarations.
    #[must_use]
    pub fn builder() -> OperationCapabilitiesBuilder {
        OperationCapabilitiesBuilder::default()
    }

    /// Returns modes explicitly declared for this model and operation.
    ///
    /// # Errors
    /// Returns a capability error for a missing or empty declaration.
    pub fn require_operation(
        &self,
        model: &ModelRef,
        operation: InferenceOperation,
    ) -> Result<&[OperationSupport]> {
        self.operations
            .get(&operation)
            .filter(|options| !options.is_empty())
            .map(Vec::as_slice)
            .ok_or_else(|| Error::Capability {
                model: model.clone(),
                feature: operation.as_str().to_owned(),
            })
    }
}

/// Builder for aggregate operation support.
#[derive(Debug, Default)]
pub struct OperationCapabilitiesBuilder {
    capabilities: OperationCapabilities,
}

impl OperationCapabilitiesBuilder {
    /// Adds one distinct execution option for an operation.
    #[must_use]
    pub fn operation(mut self, operation: InferenceOperation, support: OperationSupport) -> Self {
        let modes = self.capabilities.operations.entry(operation).or_default();
        if !modes.contains(&support) {
            modes.push(support);
        }
        self
    }

    /// Finishes the descriptor.
    #[must_use]
    pub fn build(self) -> OperationCapabilities {
        self.capabilities
    }
}

/// One host-advertised execution option. Grouped by mode: an HTTP fallback
/// does not imply the runtime supports bidirectional transport.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OperationSupport {
    /// How the host expects the operation to execute.
    pub execution: ExecutionMode,
    /// Which transport this execution needs.
    pub transport: OperationTransport,
    /// Content accepted and produced in this mode.
    pub modalities: ModalityCapabilities,
}
