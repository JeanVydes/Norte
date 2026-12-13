//! Remote identity is not a URL, and local cancellation is not a remote outcome.
use super::InferenceOperation;
use crate::{Error, ProviderId, Result};
use serde::{Deserialize, Serialize};

/// A persistable, non-secret provider job address. A worker must validate the
/// namespace and encode the id according to its own wire's resource grammar.
/// The host assigns distinct scopes to independently routed accounts, service planes
/// or job collections sharing a provider identity. Reusing a scope for two such
/// collections with overlapping IDs makes old references indistinguishable.
/// Signed URLs, credentials and transfer locators do not belong here.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "StoredRef")]
pub struct JobRef {
    operation: InferenceOperation,
    provider: ProviderId,
    scope: Option<String>,
    id: String,
}

#[derive(Deserialize)]
struct StoredRef {
    operation: InferenceOperation,
    provider: ProviderId,
    scope: Option<String>,
    id: String,
}

impl TryFrom<StoredRef> for JobRef {
    type Error = Error;
    fn try_from(value: StoredRef) -> Result<Self> {
        Self::new(value.operation, value.provider, value.scope, value.id)
    }
}

impl std::fmt::Debug for JobRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobRef")
            .field("operation", &self.operation)
            .field("provider", &self.provider)
            .finish_non_exhaustive()
    }
}

impl JobRef {
    /// Bind an opaque provider-issued identifier to an operation and account.
    ///
    /// # Errors
    ///
    /// Returns an invalid-id error for empty, oversized or control-bearing values.
    pub fn new(
        operation: InferenceOperation,
        provider: ProviderId,
        scope: Option<String>,
        id: impl Into<String>,
    ) -> Result<Self> {
        let id = id.into();
        let valid = |value: &str| {
            !value.trim().is_empty() && value.len() <= 2048 && !value.chars().any(char::is_control)
        };
        if !valid(&id) || scope.as_deref().is_some_and(|s| !valid(s)) {
            return Err(Error::InvalidId("remote job id or namespace".into()));
        }
        Ok(Self {
            operation,
            provider,
            scope,
            id,
        })
    }
    /// The provider-issued identifier, never an HTTP destination.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
    /// The host's configured provider identity.
    #[must_use]
    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }
    /// The host's account/deployment namespace, if configured.
    #[must_use]
    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }
    /// Which operation owns the job.
    #[must_use]
    pub fn operation(&self) -> InferenceOperation {
        self.operation
    }
    /// Checks ownership before any authenticated request is prepared.
    ///
    /// # Errors
    ///
    /// Returns an invalid-input error on any namespace or operation mismatch.
    pub fn validate_owner(
        &self,
        operation: InferenceOperation,
        provider: &ProviderId,
        scope: Option<&str>,
    ) -> Result<()> {
        if self.operation != operation || &self.provider != provider || self.scope() != scope {
            return Err(Error::InvalidInput(
                "remote job belongs to another operation, provider or namespace".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::{ExecutionMode, JobPhase, OperationSupport, OperationTransport};
    use crate::{ModalityCapabilities, ModelId, ModelRef, OperationCapabilities};

    #[test]
    fn references_cannot_be_reused_across_accounts_or_operations() -> Result<()> {
        let provider = ProviderId::new("fake")?;
        let job = JobRef::new(
            InferenceOperation::Batch,
            provider.clone(),
            Some("team".into()),
            "provider-job",
        )?;
        let bytes = serde_json::to_vec(&job)?;
        let saved: JobRef = serde_json::from_slice(&bytes)?;
        saved.validate_owner(InferenceOperation::Batch, &provider, Some("team"))?;
        assert!(
            saved
                .validate_owner(InferenceOperation::VideoGeneration, &provider, Some("team"))
                .is_err()
        );
        assert!(
            saved
                .validate_owner(InferenceOperation::Batch, &provider, None)
                .is_err()
        );
        let mut invalid = serde_json::to_value(job)?;
        invalid["id"] = serde_json::json!("");
        assert!(serde_json::from_value::<JobRef>(invalid).is_err());
        assert_eq!(JobPhase::Other("not-yet-known".into()).is_terminal(), None);
        Ok(())
    }

    #[test]
    fn independent_collections_can_reuse_the_same_remote_id_in_one_account() -> Result<()> {
        let provider = ProviderId::new("gateway")?;
        let batch = InferenceOperation::Batch;
        let make = |scope: &str| JobRef::new(batch, provider.clone(), Some(scope.into()), "job-1");
        let persisted = serde_json::json!({
            "operation":"batch", "provider":"gateway", "scope":"account/primary", "id":"job-1"
        });
        let first: JobRef = serde_json::from_value(persisted.clone())?;
        assert_eq!(first, make("account/primary")?);
        assert_eq!(serde_json::to_value(&first)?, persisted);
        let second = make("account/archive")?;
        assert_ne!(first, second);
        for (job, other) in [(&first, &second), (&second, &first)] {
            let restored: JobRef = serde_json::from_slice(&serde_json::to_vec(job)?)?;
            restored.validate_owner(batch, &provider, job.scope())?;
            assert!(
                restored
                    .validate_owner(batch, &provider, other.scope())
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn capability_declarations_keep_distinct_execution_modes() -> Result<()> {
        let model = ModelRef::new(ProviderId::new("fake")?, ModelId::new("local")?);
        let unary = OperationSupport {
            execution: ExecutionMode::Unary,
            transport: OperationTransport::Http,
            modalities: ModalityCapabilities::default(),
        };
        let caps = OperationCapabilities::builder()
            .operation(InferenceOperation::Rerank, unary.clone())
            .operation(InferenceOperation::Rerank, unary.clone())
            .build();
        assert_eq!(
            caps.require_operation(&model, InferenceOperation::Rerank)?,
            [unary]
        );
        assert!(
            caps.require_operation(&model, InferenceOperation::Decision)
                .is_err()
        );
        Ok(())
    }
}
