//! What a failure means: whether a host may retry it, and whether the request
//! ever reached the provider.
//!
//! These are classifications of a [`norte_core::Error`], not of the transport's
//! own state, so a host can apply them to an error that came from anywhere.

use serde_json::Value;

use norte_core::{Error, ProviderErrorKind};

use super::STAGE;

/// Whether a failure may clear on its own, so a host may retry the call: a rate
/// limit, an overloaded model, a server error, or a transport failure.
///
/// This is the host's helper, not the transport's rule. The transport itself
/// retries only a connection that never reached the provider (see
/// [`TransportPolicy`](crate::TransportPolicy)), since a retry after the
/// provider started working can make it work twice. The host decides whether
/// retrying is safe for its own operation and should respect any
/// [`retry_after`](Error::retry_after) the provider asked for. This
/// classification does not promise resumable sessions.
#[must_use]
pub fn is_transient(error: &Error) -> bool {
    matches!(
        error.provider_kind(),
        Some(
            ProviderErrorKind::RateLimited
                | ProviderErrorKind::ServerError
                | ProviderErrorKind::ModelOverloaded
                | ProviderErrorKind::Transport
        )
    )
}

/// Whether the request failed before reaching the provider, so retrying it
/// cannot make the provider work twice.
///
/// It is what a retry policy decides on, so it is part of the crate's surface
/// even though the client no longer retries by itself: the policy is applied
/// by whoever drives the transport.
pub fn never_reached_provider(error: &Error) -> bool {
    matches!(
        error,
        Error::Provider(provider)
            if provider.kind == ProviderErrorKind::Transport
                && provider.extensions.get(STAGE).and_then(Value::as_str) == Some("connect")
    )
}

/// Maps a `reqwest` failure onto the neutral error, naming the stage it
/// happened in so a retry can tell "never reached the provider" from "may
/// already be running".
///
/// The URL is removed before the error is turned into text: `reqwest` keeps it
/// on the error itself, and a URL can carry a credential in its query or a
/// hosted object's signature in its path. Asking the dependency to drop it is
/// exact, where trimming the message afterwards would depend on how it happens
/// to be formatted.
pub(crate) fn transport(error: reqwest::Error) -> Error {
    let (kind, stage) = if error.is_timeout() {
        (ProviderErrorKind::Transport, "timeout")
    } else if error.is_connect() {
        (ProviderErrorKind::Transport, "connect")
    } else if error.is_decode() {
        (ProviderErrorKind::Decode, "decode")
    } else {
        (ProviderErrorKind::Transport, "stream")
    };
    Error::provider(
        norte_core::ProviderError::new(kind, error.without_url().to_string())
            .with_extension(STAGE, Value::from(stage)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A URL never reaches the neutral error, whatever `reqwest` formats.
    #[tokio::test]
    async fn a_url_never_reaches_the_neutral_error() {
        // A connection to a closed port fails inside reqwest, with its URL on
        // the error: the real shape, not a hand-written message.
        let error = reqwest::Client::new()
            .get("http://127.0.0.1:1/v1/files?key=secret")
            .send()
            .await
            .expect_err("nothing listens on port 1");
        let mapped = transport(error);
        let message = mapped.to_string();
        assert!(!message.contains("secret"), "{message}");
        assert!(!message.contains("127.0.0.1"), "{message}");
    }
}
