//! The prompt-cache breakpoints a request places, and the TTL they carry.
//!
//! `Converse` caches at explicit checkpoints: a `cachePoint` element inside the
//! system field, a message's content, or the tool list. Its position is the
//! whole meaning, so the encoder places one exactly where a boundary lands and
//! nowhere else. The TTL is the host's extension, because it is a pricing knob
//! of this vendor and not a neutral field.

use norte_core::{Error, ModelRequest, Result};
use serde_json::Value;

use super::extensions::CACHE_TTL;
use crate::WIRE_CONVERSE;

/// The TTL a breakpoint may carry: the two lifetimes the wire documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CacheTtl {
    /// The default lifetime, five minutes.
    FiveMinutes,
    /// One hour, for a prefix reused less often.
    OneHour,
}

impl CacheTtl {
    /// The wire spelling.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5m",
            Self::OneHour => "1h",
        }
    }

    /// The TTL a wire value names, or `None` for anything that is not one of
    /// the two the wire has.
    fn from_str(value: &str) -> Option<Self> {
        match value {
            "5m" => Some(Self::FiveMinutes),
            "1h" => Some(Self::OneHour),
            _ => None,
        }
    }
}

/// The requested TTL, read from the request's vendor extensions.
///
/// A value the wire does not know is refused, not dropped: a host that asked
/// for a TTL and got the default would be paying for a cache it did not want.
///
/// # Errors
///
/// Returns a capability error when the extension names a TTL this wire cannot
/// express.
pub(crate) fn cache_ttl(request: &ModelRequest) -> Result<Option<String>> {
    let requested: Option<&Value> = request.extensions.iter().find_map(|(key, value)| {
        (key.family().map(norte_core::WireFamily::as_str) == Some(WIRE_CONVERSE)
            && key.path() == Some(CACHE_TTL))
        .then_some(value)
    });
    let Some(value) = requested else {
        return Ok(None);
    };
    let text = value.as_str().ok_or_else(|| Error::Capability {
        model: request.model.clone(),
        feature: format!("a cache TTL that is not a string on wire {WIRE_CONVERSE}"),
    })?;
    CacheTtl::from_str(text)
        .map(|ttl| Some(ttl.as_str().to_owned()))
        .ok_or_else(|| Error::Capability {
            model: request.model.clone(),
            feature: format!("a cache TTL of `{text}` on wire {WIRE_CONVERSE}"),
        })
}

#[cfg(test)]
mod tests {
    use norte_core::{Message, ModelRef, ModelRequest, VendorExtensionKey};

    use super::*;

    fn request(ttl: Value) -> ModelRequest {
        let model: ModelRef = ModelRef::new(
            "bedrock".parse().expect("provider"),
            "anthropic.claude".parse().expect("model"),
        );
        let mut request = ModelRequest::new(model, vec![Message::user("x")]);
        let key: VendorExtensionKey = "bedrock.converse:cachePoint.ttl".parse().expect("key");
        request.extensions.insert(key, ttl);
        request
    }

    #[test]
    fn the_two_lifetimes_pass_and_the_rest_is_refused() {
        assert_eq!(
            cache_ttl(&request(serde_json::json!("1h"))).expect("ttl"),
            Some("1h".to_owned())
        );
        assert_eq!(
            cache_ttl(&request(serde_json::json!("5m"))).expect("ttl"),
            Some("5m".to_owned())
        );
        let error = cache_ttl(&request(serde_json::json!("7d"))).expect_err("unknown ttl");
        assert!(error.to_string().contains("7d"), "{error}");
    }

    #[test]
    fn no_extension_is_the_default() {
        let model: ModelRef = ModelRef::new(
            "bedrock".parse().expect("provider"),
            "anthropic.claude".parse().expect("model"),
        );
        let request = ModelRequest::new(model, vec![Message::user("x")]);
        assert_eq!(cache_ttl(&request).expect("none"), None);
    }
}
