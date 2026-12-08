//! The `cache_control` breakpoints this wire places, and the TTL they carry.

use norte_core::ModelRequest;
use serde::Serialize;
use serde_json::Value;

use crate::WIRE_MESSAGES;

/// A cache breakpoint.
#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct CacheControl {
    #[serde(rename = "type")]
    pub kind: CacheControlKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl: Option<&'static str>,
}

/// The only breakpoint kind the API has.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CacheControlKind {
    Ephemeral,
}

/// The vendor extension that asks for a cache TTL other than the default.
///
/// `cache_control` is `{ "type": "ephemeral", "ttl": "5m" | "1h" }`: the
/// breakpoint is the same, the entry it leaves behind lives 5 minutes by
/// default or an hour when asked. It is an extension and not a neutral field
/// because the TTL is Anthropic's own pricing knob, and the other wires have no
/// equivalent.
const CACHE_CONTROL_TTL: &str = "cache_control_ttl";

/// How long a `cache_control` breakpoint's entry lives.
///
/// The Messages API has exactly two: five minutes, the default every breakpoint
/// gets, and one hour, which is priced differently and has to be asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CacheTtl {
    /// The default lifetime, five minutes.
    #[default]
    FiveMinutes,
    /// One hour, for a prefix reused less often.
    OneHour,
}

impl CacheTtl {
    /// The wire spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FiveMinutes => "5m",
            Self::OneHour => "1h",
        }
    }

    /// The TTL a wire value names, or `None` for anything that is not one of
    /// the two the API has.
    #[must_use]
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "5m" => Some(Self::FiveMinutes),
            "1h" => Some(Self::OneHour),
            _ => None,
        }
    }
}

/// The `cache_control` object every breakpoint carries.
pub(super) fn cache_control(ttl: CacheTtl) -> CacheControl {
    CacheControl {
        kind: CacheControlKind::Ephemeral,
        // The default is what an omitted `ttl` means, so it is not written.
        ttl: match ttl {
            CacheTtl::FiveMinutes => None,
            ttl @ CacheTtl::OneHour => Some(ttl.as_str()),
        },
    }
}

/// The requested TTL, read from the request's vendor extensions.
///
/// A value that is not one of the two TTLs is the default, not an error the
/// host only discovers from the provider.
pub(super) fn cache_ttl(request: &ModelRequest) -> CacheTtl {
    request
        .extensions
        .iter()
        .find_map(|(key, value)| {
            (key.path() == Some(CACHE_CONTROL_TTL)
                && key.family().map(norte_core::WireFamily::as_str) == Some(WIRE_MESSAGES))
            .then(|| value.as_str().and_then(CacheTtl::from_str))
            .flatten()
        })
        .unwrap_or_default()
}

/// Whether `position` is the last block of a marked prefix.
pub(super) fn boundary_at(boundaries: &[u32], position: usize) -> bool {
    let end = u32::try_from(position.saturating_add(1)).unwrap_or(u32::MAX);
    boundaries.contains(&end)
}

/// Whether any block of the body carries a `cache_control` marker.
pub(super) fn has_cache_control(body: &Value) -> bool {
    fn has_marker(block: &Value) -> bool {
        block.get("cache_control").is_some()
    }

    fn blocks_have_marker(blocks: &Value) -> bool {
        blocks
            .as_array()
            .is_some_and(|items| items.iter().any(has_marker))
    }

    has_marker(body)
        || body.get("system").is_some_and(blocks_have_marker)
        || body.get("tools").is_some_and(blocks_have_marker)
        || body
            .get("messages")
            .and_then(Value::as_array)
            .is_some_and(|messages| {
                messages.iter().any(|message| {
                    has_marker(message) || message.get("content").is_some_and(blocks_have_marker)
                })
            })
}
