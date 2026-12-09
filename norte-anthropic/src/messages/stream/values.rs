//! Error decoding and the streaming test entry point.
use norte_core::{Error, ProviderError, ProviderErrorKind};
use serde_json::Value;

pub(super) fn stream_error(value: &Value) -> Error {
    let error = value.get("error").unwrap_or(value);
    let message = norte_core::wire::opt_str(error, "message").unwrap_or("anthropic stream error");
    let kind = match norte_core::wire::opt_str(error, "type") {
        Some("overloaded_error") => ProviderErrorKind::ModelOverloaded,
        Some("api_error") => ProviderErrorKind::ServerError,
        Some("rate_limit_error") => ProviderErrorKind::RateLimited,
        Some("authentication_error") => ProviderErrorKind::Authentication,
        Some("permission_error") => ProviderErrorKind::Permission,
        Some("not_found_error") => ProviderErrorKind::NotFound,
        Some("request_too_large" | "invalid_request_error") => ProviderErrorKind::InvalidRequest,
        Some("content_filter") => ProviderErrorKind::ContentFilter,
        _ => ProviderErrorKind::Other,
    };
    let mut provider = ProviderError::new(kind, message.to_owned());
    if let Some(code) = norte_core::wire::opt_str(error, "type") {
        provider = provider.with_code(code.to_owned());
    }
    Error::provider(provider)
}

#[cfg(feature = "fuzz")]
use norte_core::{Result, StreamEvent};

#[cfg(feature = "fuzz")]
use crate::continuity::AnthropicContinuity;

#[cfg(feature = "fuzz")]
use super::decoder::Decoder;

/// A stateful entry point the `fuzz` crate drives with arbitrary `SSE` payloads.
///
/// Enabled by the `fuzz` feature. It is not part of the supported API.
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub struct FuzzMessages {
    decoder: Decoder,
}

#[cfg(feature = "fuzz")]
impl FuzzMessages {
    /// Creates a decoder bound to `continuity`.
    #[must_use]
    pub fn new(continuity: AnthropicContinuity) -> Self {
        Self {
            decoder: Decoder::new(continuity, &norte_http::Quirks::new()),
        }
    }

    /// Decodes one raw `SSE` `data` payload.
    ///
    /// # Errors
    ///
    /// Returns a codec error for malformed input.
    pub fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        self.decoder.decode(data)
    }
}
