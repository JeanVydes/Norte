//! What addresses a remote file.

use serde::{Deserialize, Serialize};

use crate::id::ProviderId;

/// The reference a provider file is addressed by: who holds it, in which
/// configured scope, and under which remote id.
///
/// It is serializable because it travels inside persisted media parts, so it
/// must survive a restart and stay usable with an adapter rebuilt from
/// configuration. It never holds a secret: authorization is the provider's.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProviderFileRef {
    /// The provider that holds the file.
    pub provider: ProviderId,
    /// The opaque administrative id the provider assigned.
    pub id: String,
    /// The configured space the file belongs to, when the host names one.
    ///
    /// It is an opaque, non-secret identifier the host chooses (a project, a
    /// workspace, a deployment name). Two adapters can speak the same API and
    /// still see different files, and this is what tells their references
    /// apart. It is never an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
}

impl ProviderFileRef {
    /// A reference to `id` at `provider`, in no particular scope.
    #[must_use]
    pub fn new(provider: ProviderId, id: impl Into<String>) -> Self {
        Self {
            provider,
            id: id.into(),
            scope: None,
        }
    }

    /// The same reference, in `scope`.
    #[must_use]
    pub fn with_scope(mut self, scope: impl Into<String>) -> Self {
        self.scope = Some(scope.into());
        self
    }
}
