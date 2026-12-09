//! What addresses a remote file.

use serde::{Deserialize, Serialize};

use crate::id::ProviderId;

/// The reference a provider file is addressed by: who holds it, in which
/// configured scope, and under which remote id.
///
/// It is serializable because it travels inside persisted media parts, so it
/// must survive a restart and stay usable with an adapter rebuilt from
/// configuration. It never holds a secret: authorization is the provider's.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProviderFileRef {
    /// The provider that holds the file.
    pub provider: ProviderId,
    /// The opaque administrative id the provider assigned.
    pub id: String,
    /// The separate locator for inference, when the provider reports one.
    /// Never use this value as the address of an authenticated Files request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inference_uri: Option<String>,
    /// The configured space the file belongs to, when the host names one.
    ///
    /// It is an opaque, non-secret identifier the host chooses (a project, a
    /// workspace, a deployment name). Two adapters can speak the same API and
    /// still see different files, and this is what tells their references
    /// apart. It is never an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

impl std::fmt::Debug for ProviderFileRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderFileRef")
            .field("provider", &self.provider)
            .field("id", &self.id)
            .field("scope", &self.scope)
            .field("has_inference_uri", &self.inference_uri.is_some())
            .finish()
    }
}

impl ProviderFileRef {
    /// A reference to `id` at `provider`, in no particular scope.
    #[must_use]
    pub fn new(provider: ProviderId, id: impl Into<String>) -> Self {
        Self {
            provider,
            id: id.into(),
            inference_uri: None,
            scope: None,
        }
    }

    /// Checks that a concrete Files adapter owns this reference.
    ///
    /// # Errors
    ///
    /// Returns a file-unavailable error when either the provider or the
    /// host-configured opaque scope differs, before any remote operation.
    pub fn validate_owner(&self, provider: &ProviderId, scope: Option<&str>) -> crate::Result<()> {
        if &self.provider != provider || self.scope.as_deref() != scope {
            return Err(crate::Error::ProviderFileUnavailable {
                provider: self.provider.clone(),
                file_id: self.id.clone(),
                reason: "the file belongs to a different provider or scope".to_owned(),
            });
        }
        Ok(())
    }

    /// The same reference, in `scope`.
    #[must_use]
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }
}
