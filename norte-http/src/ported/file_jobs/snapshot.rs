//! Scoped snapshot construction after decoding the native job representation.
use super::{
    BatchCounts, BatchJob, FileBatch, InferenceOperation, JobPhase, JobRef, ProviderFileRef,
    Result, segment,
};
/// Wire-decoded progress and administrative identifiers; ownership is bound by the transport.
pub struct Snapshot {
    /// Provider-reported id.
    pub id: String,
    /// Provider-reported status.
    pub status: String,
    /// Provider-reported phase.
    pub phase: JobPhase,
    /// Provider-reported counts.
    pub counts: BatchCounts,
    /// Provider-reported output.
    pub output: Option<String>,
    /// Provider-reported errors.
    pub errors: Option<String>,
}
impl FileBatch {
    pub(crate) fn snapshot(&self, snapshot: Snapshot) -> Result<BatchJob> {
        let Snapshot {
            id,
            status,
            phase,
            counts,
            output,
            errors,
        } = snapshot;
        segment(&id)?;
        let file = |id: String| -> Result<ProviderFileRef> {
            segment(&id)?;
            let mut f = ProviderFileRef::new(self.binding.profile().provider().clone(), id);
            f.scope.clone_from(&self.scope);
            Ok(f)
        };
        Ok(BatchJob {
            reference: JobRef::new(
                InferenceOperation::Batch,
                self.binding.profile().provider().clone(),
                self.scope.clone(),
                id,
            )?,
            phase: Some(phase),
            native_status: Some(status),
            counts,
            output: output.map(file).transpose()?,
            errors: errors.map(file).transpose()?,
            storage_output: None,
        })
    }
}
