//! Hex encoding of a hash, and its parsing back.

const HEX: &[u8; 16] = b"0123456789abcdef";

pub(super) fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        // A nibble is 0..=15, and HEX has sixteen entries, so both lookups
        // always hit; `get` says that without an indexing panic to prove it.
        let high = byte >> 4;
        let low = byte & 0x0f;
        if let (Some(high), Some(low)) = (HEX.get(usize::from(high)), HEX.get(usize::from(low))) {
            out.push(char::from(*high));
            out.push(char::from(*low));
        }
    }
    out
}

pub(super) fn decode_hex(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (slot, chunk) in out.iter_mut().zip(value.as_bytes().chunks_exact(2)) {
        let (high, low) = match chunk {
            [high, low, ..] => (char::from(*high), char::from(*low)),
            _ => return None,
        };
        *slot = u8::try_from(
            high.to_digit(16)?
                .checked_mul(16)?
                .checked_add(low.to_digit(16)?)?,
        )
        .ok()?;
    }
    Some(out)
}

macro_rules! content_hash {
    ($name:ident) => {
        /// A content hash: 32 bytes of SHA-256, lowercase hex on the wire.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name([u8; 32]);

        impl $name {
            /// The hash of `bytes`.
            #[must_use]
            pub fn of(bytes: &[u8]) -> Self {
                Self(Sha256::digest(bytes).into())
            }

            /// The 32 raw bytes.
            #[must_use]
            pub fn as_bytes(&self) -> &[u8; 32] {
                &self.0
            }

            /// The hash in lowercase hex.
            #[must_use]
            pub fn to_hex(self) -> String {
                encode_hex(&self.0)
            }
        }

        impl Display for $name {
            fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
                f.write_str(&encode_hex(&self.0))
            }
        }

        impl FromStr for $name {
            type Err = Error;

            fn from_str(value: &str) -> Result<Self> {
                decode_hex(value).map(Self).ok_or_else(|| {
                    Error::InvalidId(format!("{}: not a 32-byte hex hash", stringify!($name)))
                })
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

            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                let pattern = match generator.contract() {
                    schemars::generate::Contract::Deserialize => "^[0-9A-Fa-f]{64}$",
                    _ => "^[0-9a-f]{64}$",
                };
                schemars::json_schema!({
                    "type": "string",
                    "description": "A 32-byte SHA-256 content hash in hex.",
                    "minLength": 64,
                    "maxLength": 64,
                    "pattern": pattern,
                })
            }
        }

        impl Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
            where
                S: serde::Serializer,
            {
                serializer.serialize_str(&encode_hex(&self.0))
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                decode_hex(&value).map(Self).ok_or_else(|| {
                    serde::de::Error::custom(format!(
                        "{}: expected a 32-byte hex hash",
                        stringify!($name)
                    ))
                })
            }
        }
    };
}
