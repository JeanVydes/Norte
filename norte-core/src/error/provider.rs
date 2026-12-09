//! The provider failure, normalized but lossless, and its taxonomy.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Common provider taxonomy. Every vendor wire error is mapped onto exactly one
/// of these kinds; the vendor code, message and any extra payload survive in
/// [`ProviderError`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ProviderErrorKind {
    /// The request was throttled.
    RateLimited,
    /// The account is out of quota or a hard billing limit was reached. Unlike a
    /// rate limit this never clears on its own, so it must not be retried.
    QuotaExceeded,
    /// The request was rejected as malformed or unsupported.
    InvalidRequest,
    /// The credential is missing or invalid.
    Authentication,
    /// The credential is valid but is not allowed to do this.
    Permission,
    /// The addressed resource does not exist.
    NotFound,
    /// The provider refused the content.
    ContentFilter,
    /// The model is temporarily overloaded.
    ModelOverloaded,
    /// The provider failed on its side.
    ServerError,
    /// The connection failed before or during the exchange.
    Transport,
    /// The response could not be decoded.
    Decode,
    /// The caller cancelled.
    Cancelled,
    /// A failure that fits no other kind.
    Other,
}

/// A provider failure, normalized but lossless.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ProviderError {
    /// The normalized kind.
    pub kind: ProviderErrorKind,
    /// The provider's message, as it sent it.
    pub message: String,
    /// The provider's own error code, where it has one.
    pub code: Option<String>,
    /// The HTTP status, where there was one.
    pub status: Option<u16>,
    /// How long the provider asked the caller to wait.
    pub retry_after: Option<Duration>,
    /// Number of connection retries the shared HTTP transport performed.
    pub transport_retries: u32,
    /// Anything else the payload carried, kept verbatim.
    pub extensions: BTreeMap<String, Value>,
}

impl ProviderError {
    /// A failure of one kind, with its message and nothing else.
    pub fn new(kind: ProviderErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            code: None,
            status: None,
            retry_after: None,
            transport_retries: 0,
            extensions: BTreeMap::new(),
        }
    }

    /// Sets the provider's own error code.
    #[must_use]
    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// Sets the HTTP status the provider answered with.
    #[must_use]
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }

    /// Sets how long the provider asked the caller to wait.
    #[must_use]
    pub fn with_retry_after(mut self, retry_after: Duration) -> Self {
        self.retry_after = Some(retry_after);
        self
    }

    /// Sets the number of connection retries performed before this failure.
    #[must_use]
    pub fn with_transport_retries(mut self, retries: u32) -> Self {
        self.transport_retries = retries;
        self
    }

    /// Keeps one more field of the provider's payload under its own key.
    #[must_use]
    pub fn with_extension(mut self, key: impl Into<String>, value: Value) -> Self {
        self.extensions.insert(key.into(), value);
        self
    }
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)?;
        if let Some(code) = &self.code {
            write!(f, " (code {code})")?;
        }
        if let Some(status) = self.status {
            write!(f, " (status {status})")?;
        }
        Ok(())
    }
}

impl std::error::Error for ProviderError {}
