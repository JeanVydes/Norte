//! Validated neutral prompt-cache routing key.

use std::fmt::{Display, Formatter};
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Maximum UTF-8 byte length of a [`CacheKey`].
pub const MAX_CACHE_KEY_LEN: usize = 256;

/// A validated, provider-neutral key identifying a stable prompt prefix for
/// cache routing (for example `OpenAI`'s `prompt_cache_key`).
///
/// The key carries no session lifecycle semantics inside the SDK; hosts choose
/// a stable identifier appropriate to their authority boundary.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CacheKey(String);

impl CacheKey {
    /// Validates and stores `value` as a cache key.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidId`] when `value` is empty, exceeds
    /// [`MAX_CACHE_KEY_LEN`] bytes, contains ASCII control characters, or is
    /// only whitespace.
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        let valid = !value.is_empty()
            && value.len() <= MAX_CACHE_KEY_LEN
            && !value.trim().is_empty()
            && !value.bytes().any(|byte| byte < 0x20 || byte == 0x7f);
        if valid {
            Ok(Self(value))
        } else {
            Err(Error::InvalidId(
                "cache key must be 1..=256 bytes without control characters".to_owned(),
            ))
        }
    }

    /// The key as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for CacheKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for CacheKey {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for CacheKey {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        Self::new(value)
    }
}

impl TryFrom<&str> for CacheKey {
    type Error = Error;

    fn try_from(value: &str) -> Result<Self> {
        Self::new(value)
    }
}

impl TryFrom<String> for CacheKey {
    type Error = Error;

    fn try_from(value: String) -> Result<Self> {
        Self::new(value)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for CacheKey {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("CacheKey")
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed(concat!(module_path!(), "::CacheKey"))
    }

    fn json_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "minLength": 1,
            "maxLength": MAX_CACHE_KEY_LEN,
        })
    }
}

impl Serialize for CacheKey {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for CacheKey {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}
