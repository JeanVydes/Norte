//! A failed `HTTP` answer, as the provider error every transport returns.
//!
//! The mapping is the same whichever runtime got the answer: a `429` is a rate
//! limit whether it came from `reqwest`, a browser or a `WASI` host. Keeping it
//! here is what makes the three transports behave alike on an error.

use std::time::Duration;

use serde_json::Value;

use norte_core::{Error, ProviderError, ProviderErrorKind};

use crate::transport::parse_retry_delay;

/// The provider error for a non-success status.
///
/// The kind comes from the status and the vendor's own code, the message from
/// the body, and the delay from the `Retry-After` header or the body's
/// `google.rpc.RetryInfo` detail.
#[must_use]
pub(crate) fn status_error(status: u16, body: &str, retry_after: Option<Duration>) -> Error {
    let code = error_code(body);
    let kind = match (status, code.as_deref()) {
        (429, Some("insufficient_quota" | "billing_hard_limit_reached")) => {
            ProviderErrorKind::QuotaExceeded
        }
        (429, _) => ProviderErrorKind::RateLimited,
        (401, _) => ProviderErrorKind::Authentication,
        (403, _) => ProviderErrorKind::Permission,
        (404, _) => ProviderErrorKind::NotFound,
        (529, _) => ProviderErrorKind::ModelOverloaded,
        (500..=599, _) => ProviderErrorKind::ServerError,
        (400..=499, _) => ProviderErrorKind::InvalidRequest,
        _ => ProviderErrorKind::Other,
    };
    let message = error_message(body).unwrap_or_else(|| format!("HTTP {status}"));
    let mut provider = ProviderError::new(kind, message).with_status(status);
    if let Some(code) = code {
        provider = provider.with_code(code);
    }
    if let Some(retry_after) = retry_after.or_else(|| body_retry_delay(body)) {
        provider = provider.with_retry_after(retry_after);
    }
    Error::provider(provider)
}

/// Reads the delay Google sends in a `google.rpc.RetryInfo` detail instead of a
/// `Retry-After` header.
fn body_retry_delay(body: &str) -> Option<Duration> {
    let value: Value = serde_json::from_str(body).ok()?;
    let error = value.get("error").unwrap_or(&value);
    error
        .get("details")
        .and_then(Value::as_array)?
        .iter()
        .find_map(|detail| detail.get("retryDelay").and_then(Value::as_str))
        .and_then(parse_retry_delay)
}

fn error_code(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let error = value.get("error").unwrap_or(&value);
    error
        .get("code")
        .or_else(|| error.get("type"))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn error_message(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let error = value.get("error").unwrap_or(&value);
    if let Some(message) = error.get("message").and_then(Value::as_str) {
        return Some(message.to_owned());
    }
    error.as_str().map(ToOwned::to_owned)
}
