//! The one error type the shared types fail with.
//!
//! `norte-core` has the full domain error, but it depends on this crate, so the
//! shared types cannot use it. They use this smaller one instead, and the core
//! converts it into its own at the boundary.

use thiserror::Error;

/// The crate's result type.
pub type Result<T> = std::result::Result<T, Error>;

/// Everything the shared types can fail with.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// An argument the caller supplied is not valid.
    #[error("invalid input: {0}")]
    InvalidInput(String),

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

    /// A document could not be encoded or decoded.
    #[error("codec error: {0}")]
    Codec(String),

    /// A failure that fits no other variant.
    #[error("{0}")]
    Other(String),
}
