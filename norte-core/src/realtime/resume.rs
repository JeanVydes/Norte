//! Provider-issued reconnect state. The caller decides whether, when and where
//! to persist it; it must be protected like the conversation to which it grants access.
use crate::{Error, ModelRef, Result};
/// A sensitive resume handle bound to the model, provider and account namespace.
#[derive(Clone)]
pub struct ResumeHandle {
    model: ModelRef,
    scope: Option<String>,
    token: String,
}
impl ResumeHandle {
    /// Restore a provider-issued handle with its original non-secret scope.
    ///
    /// # Errors
    /// Rejects empty, oversized, or control-bearing handles.
    pub fn new(model: ModelRef, scope: Option<String>, token: String) -> Result<Self> {
        if token.is_empty() || token.len() > 4096 || token.chars().any(char::is_control) {
            return Err(Error::InvalidId("invalid realtime resume handle".into()));
        }
        Ok(Self {
            model,
            scope,
            token,
        })
    }
    /// Expose the sensitive wire value only for this exact credential namespace.
    ///
    /// # Errors
    /// Rejects use with a different model, host provider identity or account.
    pub fn for_owner(&self, model: &ModelRef, scope: Option<&str>) -> Result<&str> {
        if model != &self.model || scope != self.scope.as_deref() {
            return Err(Error::InvalidInput(
                "realtime resume namespace mismatch".into(),
            ));
        }
        Ok(&self.token)
    }
}
