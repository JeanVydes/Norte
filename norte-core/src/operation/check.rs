//! Validate an execution request against one host-declared mode, not the
//! union of unrelated endpoints or transports on the same model.
use super::{ExecutionMode, InferenceOperation, OperationSupport, OperationTransport};
use crate::{Error, Modality, ModelRef, Result};

/// The mode, transport and modalities for one proposed call. A provider
/// request's typed parameters and numeric limits remain the port's concern.
pub struct OperationRequirements<'a> {
    /// Required mode, including only the job actions the host needs.
    pub execution: &'a ExecutionMode,
    /// Transport that will actually be used.
    pub transport: OperationTransport,
    /// Required input modalities.
    pub input: &'a [Modality],
    /// Required output modalities.
    pub output: &'a [Modality],
}
impl super::OperationCapabilities {
    /// Select one declared option satisfying the whole call. In particular a
    /// cancel action on one job wire does not imply it on a different wire.
    ///
    /// # Errors
    ///
    /// A missing operation or incompatible combination is a capability error.
    pub fn check_operation(
        &self,
        model: &ModelRef,
        operation: InferenceOperation,
        required: &OperationRequirements<'_>,
    ) -> Result<&OperationSupport> {
        self.require_operation(model, operation)?
            .iter()
            .find(|support| {
                let mode = match (&support.execution, required.execution) {
                    (ExecutionMode::Job(offered), ExecutionMode::Job(needed)) => {
                        needed.is_subset(offered)
                    }
                    (offered, needed) => offered == needed,
                };
                mode && support.transport == required.transport
                    && required
                        .input
                        .iter()
                        .all(|m| support.modalities.supports_input(*m))
                    && required
                        .output
                        .iter()
                        .all(|m| support.modalities.supports_output(*m))
            })
            .ok_or_else(|| Error::Capability {
                model: model.clone(),
                feature: format!(
                    "{}: unsupported execution mode, transport, modalities or lifecycle action",
                    operation.as_str()
                ),
            })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::JobAction;
    use crate::{ModalityCapabilities, OperationCapabilities};
    #[test]
    fn requirements_cannot_be_assembled_from_unrelated_declared_modes() -> Result<()> {
        let op = InferenceOperation::VideoGeneration;
        let model = ModelRef::new("host".parse()?, "video".parse()?);
        let input = ModalityCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Video)
            .build();
        let http = OperationSupport {
            execution: ExecutionMode::Job([JobAction::Retrieve].into()),
            transport: OperationTransport::Http,
            modalities: input.clone(),
        };
        let alternative = OperationSupport {
            execution: ExecutionMode::Job([JobAction::Cancel].into()),
            transport: OperationTransport::StreamingUpload,
            modalities: input,
        };
        let caps = OperationCapabilities::builder()
            .operation(op, http)
            .operation(op, alternative)
            .build();
        let cancel = ExecutionMode::Job([JobAction::Cancel].into());
        let need = OperationRequirements {
            execution: &cancel,
            transport: OperationTransport::Http,
            input: &[Modality::Text],
            output: &[Modality::Video],
        };
        assert!(caps.check_operation(&model, op, &need).is_err());
        assert!(
            caps.check_operation(
                &model,
                op,
                &OperationRequirements {
                    transport: OperationTransport::StreamingUpload,
                    ..need
                }
            )
            .is_ok()
        );
        Ok(())
    }
}
