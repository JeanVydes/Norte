use std::fmt::{Display, Formatter};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use crate::error::{Error, Result};

mod cache_key;
mod extension_key;
#[macro_use]
mod hex;

pub use cache_key::*;
pub use extension_key::*;
use hex::{decode_hex, encode_hex};

macro_rules! entity_id {
    ($name:ident) => {
        /// An opaque, randomly generated identifier.
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            /// A fresh, random identifier.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            /// The identifier as a UUID.
            #[must_use]
            pub fn into_uuid(self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl Display for $name {
            fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
                Display::fmt(&self.0, f)
            }
        }

        impl FromStr for $name {
            type Err = Error;

            fn from_str(value: &str) -> Result<Self> {
                Uuid::parse_str(value)
                    .map(Self)
                    .map_err(|error| Error::InvalidId(format!("{}: {error}", stringify!($name))))
            }
        }

        impl From<Uuid> for $name {
            fn from(value: Uuid) -> Self {
                Self(value)
            }
        }

        impl AsRef<Uuid> for $name {
            fn as_ref(&self) -> &Uuid {
                &self.0
            }
        }
    };
}

entity_id!(NodeId);
entity_id!(CorrelationId);
entity_id!(CallId);
entity_id!(GenerationId);

content_hash!(BlobId);
content_hash!(Digest);

impl Digest {
    /// The hash of `value`'s canonical JSON text.
    #[must_use]
    pub fn of_json(value: &serde_json::Value) -> Self {
        Self::of(value.to_string().as_bytes())
    }
}

const NAME_ID_MAX_LEN: usize = 128;

macro_rules! name_id {
    ($name:ident, $label:literal, $pattern:literal, $check:expr) => {
        /// A validated name identifier, stored as written.
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Validates and stores the identifier.
            ///
            /// # Errors
            ///
            /// Returns [`crate::Error::InvalidId`] when the value is empty, too
            /// long, or contains characters outside the allowed set.
            pub fn new(value: impl Into<String>) -> Result<Self> {
                let value = value.into();
                let valid = !value.is_empty() && value.len() <= NAME_ID_MAX_LEN && $check(&value);
                if valid {
                    Ok(Self(value))
                } else {
                    Err(Error::InvalidId(format!("{}: {value}", $label)))
                }
            }

            /// The identifier as a string.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Display for $name {
            fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = Error;

            fn from_str(value: &str) -> Result<Self> {
                Self::new(value)
            }
        }

        impl TryFrom<&str> for $name {
            type Error = Error;

            fn try_from(value: &str) -> Result<Self> {
                Self::new(value)
            }
        }

        impl TryFrom<String> for $name {
            type Error = Error;

            fn try_from(value: String) -> Result<Self> {
                Self::new(value)
            }
        }

        #[cfg(feature = "schema")]
        impl schemars::JsonSchema for $name {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                std::borrow::Cow::Borrowed(stringify!($name))
            }

            fn schema_id() -> std::borrow::Cow<'static, str> {
                std::borrow::Cow::Borrowed(concat!(module_path!(), "::", stringify!($name)))
            }

            fn json_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!({
                    "type": "string",
                    "minLength": 1,
                    "maxLength": NAME_ID_MAX_LEN,
                    "pattern": $pattern,
                })
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
            where
                S: serde::Serializer,
            {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                Self::new(value).map_err(serde::de::Error::custom)
            }
        }
    };
}

name_id!(
    ProviderId,
    "provider id",
    "^[a-z0-9_/-]+$",
    |value: &str| value
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '/'))
);

name_id!(
    ModelId,
    "model id",
    "^[A-Za-z0-9_.:/@-]+$",
    |value: &str| value
        .chars()
        .all(|c| { c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | ':' | '@') })
);

name_id!(ToolName, "tool name", "^[A-Za-z0-9_-]+$", |value: &str| {
    value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
});

name_id!(
    WireFamily,
    "wire family",
    "^[A-Za-z0-9_.-]+$",
    |value: &str| value
        .chars()
        .all(|c| { c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') })
);

impl WireFamily {
    /// Whether this family is among the protocol families supported by an adapter.
    #[must_use]
    pub fn matches_any(&self, supported: &[&str]) -> bool {
        supported.iter().any(|family| *family == self.as_str())
    }
}
