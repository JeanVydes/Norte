use std::time::Duration;

use thiserror::Error;

use crate::id::{BlobId, ModelRef, ProviderId, ToolName};

mod provider;

pub use provider::{ProviderError, ProviderErrorKind};

/// The crate's result type.
pub type Result<T> = std::result::Result<T, Error>;

impl From<norte_types::Error> for Error {
    /// Maps the shared types' smaller error onto this one, variant by variant:
    /// the shared crate cannot name this type because it sits below it.
    fn from(error: norte_types::Error) -> Self {
        match error {
            norte_types::Error::InvalidInput(message) => Self::InvalidInput(message),
            norte_types::Error::LimitExceeded { what, limit } => {
                Self::LimitExceeded { what, limit }
            }
            norte_types::Error::Cancelled => Self::Cancelled,
            norte_types::Error::Codec(message) => Self::Codec(message),
            norte_types::Error::Other(message) => Self::Other(message),
            other => Self::Other(other.to_string()),
        }
    }
}

/// Everything the crate can fail with.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// An argument the caller supplied is not valid.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// A layer refused the request before it reached the model.
    ///
    /// The reason is typed so a runtime can put it in the audit trail: a layer
    /// wraps one model call and knows nothing about events or sessions, so it
    /// reports *why* it stopped here and lets the caller decide what to record.
    #[error("the {} layer short-circuited the request: {reason:?}", layer)]
    ShortCircuited {
        /// The layer's name, as it appears in the audit trail.
        layer: String,
        /// Why it stopped the request.
        reason: crate::layer::ShortCircuitReason,
    },

    /// An identifier could not be parsed.
    #[error("invalid identifier: {0}")]
    InvalidId(String),

    /// No blob with that id.
    #[error("blob not found: {0}")]
    BlobNotFound(BlobId),

    /// A file the provider holds cannot be fetched.
    #[error("provider file {provider}/{file_id} is unavailable: {reason}")]
    ProviderFileUnavailable {
        /// The provider that holds the file.
        provider: ProviderId,
        /// The provider's id for the file.
        file_id: String,
        /// Why it is unavailable.
        reason: String,
    },

    /// The model cannot serve something the request needs.
    #[error("capability mismatch: model {model} does not support {feature}")]
    Capability {
        /// The model the request was built for.
        model: ModelRef,
        /// The feature it needs.
        feature: String,
    },

    /// An adapter does not offer the operation the caller asked for.
    ///
    /// It is the declared-capability refusal, not a provider failure: the
    /// adapter's [`FileCapabilities`](crate::FileCapabilities) said it cannot do
    /// this, so no request was sent.
    #[error("unsupported: {what} is not offered by {provider}")]
    Unsupported {
        /// The operation, as the caller asked for it.
        what: String,
        /// The provider that would have served it.
        provider: ProviderId,
    },

    /// The provider's continuity material cannot be replayed safely.
    #[error("continuity blocked: {0}")]
    ContinuityBlocked(String),

    /// The model called a tool the registry does not have.
    #[error("tool not found: {0}")]
    ToolNotFound(ToolName),

    /// The arguments the model sent do not parse into the tool's type.
    #[error("invalid arguments for tool {tool}: {reason}")]
    InvalidToolArguments {
        /// The tool.
        tool: ToolName,
        /// What did not fit.
        reason: String,
    },

    /// The tool ran and failed.
    #[error("tool {tool} failed: {reason}")]
    ToolFailed {
        /// The tool.
        tool: ToolName,
        /// Why it failed.
        reason: String,
        /// The tool's own error code, where it has one.
        code: Option<String>,
    },

    /// The tool did not finish within its timeout.
    #[error("tool {tool} timed out after {timeout:?}")]
    ToolTimeout {
        /// The tool.
        tool: ToolName,
        /// The timeout it exceeded.
        timeout: Duration,
    },

    /// Something exceeded a configured bound.
    #[error("{what} exceeds the configured limit of {limit}")]
    LimitExceeded {
        /// What exceeded it.
        what: String,
        /// The bound.
        limit: usize,
    },

    /// The caller cancelled.
    #[error("canceled")]
    Cancelled,

    /// The provider failed.
    #[error("provider error: {0}")]
    Provider(Box<ProviderError>),

    /// A document could not be encoded or decoded.
    #[error("codec error: {0}")]
    Codec(String),

    /// The filesystem or another IO resource failed.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// A JSON document could not be encoded or decoded.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    /// A failure that fits no other variant.
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// Wraps a provider failure.
    #[must_use]
    pub fn provider(error: ProviderError) -> Self {
        Self::Provider(Box::new(error))
    }

    /// The normalized provider kind, when this is a provider failure.
    #[must_use]
    pub fn provider_kind(&self) -> Option<ProviderErrorKind> {
        match self {
            Error::Provider(error) => Some(error.kind),
            _ => None,
        }
    }

    /// How long the provider asked the caller to wait, when it asked.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Error::Provider(error) => error.retry_after,
            _ => None,
        }
    }
}

impl From<ProviderError> for Error {
    fn from(error: ProviderError) -> Self {
        Error::Provider(Box::new(error))
    }
}
