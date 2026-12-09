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
pub(crate) fn never_reached_provider(error: &Error) -> bool {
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
pub(crate) fn transport(error: &reqwest::Error) -> Error {
    let (kind, stage) = if error.is_timeout() {
        (ProviderErrorKind::Transport, "timeout")
    } else if error.is_connect() {
        (ProviderErrorKind::Transport, "connect")
    } else if error.is_decode() {
        (ProviderErrorKind::Decode, "decode")
    } else {
        (ProviderErrorKind::Transport, "stream")
    };
    // `reqwest`'s message names the URL it tried, and a URL can carry a
    // credential in its query or a hosted object's signature in its path. The
    // neutral error keeps what explains the failure and drops the address:
    // the caller already knows where it sent the request.
    Error::provider(
        norte_core::ProviderError::new(kind, redacted(&error.to_string()))
            .with_extension(STAGE, Value::from(stage)),
    )
}

/// The error's message without the URLs it mentions.
fn redacted(message: &str) -> String {
    message
        .split_whitespace()
        .filter(|word| {
            let start = word.trim_start_matches(['(', '"', '\'']);
            !(start.starts_with("http://") || start.starts_with("https://"))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_never_reaches_the_neutral_error() {
        let message = "error sending request for url (https://api.example.com/v1/files?key=secret)";
        let redacted = redacted(message);
        assert!(!redacted.contains("secret"), "{redacted}");
        assert!(!redacted.contains("https://"), "{redacted}");
        assert!(redacted.contains("error sending request"), "{redacted}");
    }

    #[test]
    fn a_message_without_a_url_is_kept() {
        assert_eq!(redacted("connection refused"), "connection refused");
    }
}
