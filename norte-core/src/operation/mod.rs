//! Independent inference operations and their host-declared execution contracts.
//!
//! Declaring support does not install an adapter. A host binds a narrow executable
//! port separately; a native operation is never synthesized from text generation.
use crate::{Error, ModalityCapabilities, ModelRef, Result};
use serde::{Deserialize, Serialize};

mod check;
pub use check::OperationRequirements;
mod job;
pub use job::JobRef;
pub use norte_types::{ExecutionMode, InferenceOperation, JobAction, JobPhase, OperationTransport};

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

impl crate::Capabilities {
    /// Returns modes explicitly declared for this model and operation.
    /// Unknown or absent support is not silently treated as permission.
    ///
    /// # Errors
    ///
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
