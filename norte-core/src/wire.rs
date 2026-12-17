//! The small pieces every wire body is read with: base64, and a field of a
//! `JSON` object.
//!
//! A wire is a protocol, not a vendor, so these pieces are the same in every
//! adapter: one definition here, instead of a copy per provider that differs
//! only in the vendor name inside its error message. The vendor is passed in
//! so the message still says which wire rejected the payload.

mod bounded;
pub(crate) use bounded::check_json_bounded;
pub use bounded::{encode_json_bounded, write_json_bounded};

use base64::Engine as _;
use serde_json::Value;

use crate::error::{Error, Result};

/// Encodes bytes as standard base64.
#[must_use]
pub fn base64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Decodes standard base64 into bytes.
///
/// # Errors
///
/// Returns a codec error naming `wire` when the input is not valid base64.
pub fn base64_decode(wire: &str, text: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|error| Error::Codec(format!("{wire} wire: invalid base64: {error}")))
}

/// Builds an `RFC 2397` data `URL` from a MIME type and bytes.
#[must_use]
pub fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64_encode(bytes))
}

/// Reads an optional string field from a wire object.
#[must_use]
pub fn opt_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// Reads a required string field from a wire object.
///
/// # Errors
///
/// Returns a codec error naming `wire` when the field is missing or is not a
/// string.
pub fn str_field<'a>(wire: &str, value: &'a Value, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Codec(format!("{wire} wire: missing or invalid `{key}`")))
}

/// Reads a required `u32` field from a wire object.
///
/// # Errors
///
/// Returns a codec error naming `wire` when the field is missing or does not
/// fit a `u32`.
pub fn u32_field(wire: &str, value: &Value, key: &str) -> Result<u32> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|number| u32::try_from(number).ok())
        .ok_or_else(|| Error::Codec(format!("{wire} wire: missing or invalid `{key}`")))
}

/// Merges a later wire object into an earlier one.
///
/// A vendor may spread one record over several events or frames, so a later
/// value replaces an earlier one and two objects merge field by field.
pub fn merge(into: &mut Value, from: &Value) {
    match (into, from) {
        (Value::Object(target), Value::Object(source)) => {
            for (key, value) in source {
                match target.entry(key.clone()) {
                    serde_json::map::Entry::Occupied(mut slot) => merge(slot.get_mut(), value),
                    serde_json::map::Entry::Vacant(slot) => {
                        slot.insert(value.clone());
                    }
                }
            }
        }
        (slot, value) => *slot = value.clone(),
    }
}

/// Deserialize a field that may be absent, but must match `T` if present.
/// Pair with Serde's `default` on an `Option<T>`: absence stays `None`;
/// an explicit null is valid only when `T` itself accepts it.
///
/// # Errors
/// Returns the deserializer's error for a value that does not match `T`.
pub fn present<'de, D, T>(d: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

/// Typed map decoding with duplicate correlation checks.
pub mod unique;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        let bytes = b"\x00\xffopaque";
        assert_eq!(
            base64_decode("test", &base64_encode(bytes)).expect("decode"),
            bytes
        );
        assert!(base64_decode("test", "not base64!").is_err());
    }

    #[test]
    fn an_object_merges_field_by_field_and_a_scalar_replaces() {
        let mut into = serde_json::json!({"usage": {"inputTokens": 10, "outputTokens": 2}});
        merge(
            &mut into,
            &serde_json::json!({"usage": {"outputTokens": 3, "totalTokens": 13}}),
        );
        assert_eq!(
            into,
            serde_json::json!({"usage": {"inputTokens": 10, "outputTokens": 3, "totalTokens": 13}})
        );
        merge(&mut into, &serde_json::json!({"usage": 7}));
        assert_eq!(into, serde_json::json!({"usage": 7}));
    }

    #[test]
    fn a_missing_field_names_the_wire() {
        let value = serde_json::json!({});
        let error = str_field("openai", &value, "id").expect_err("missing");
        assert!(error.to_string().contains("openai"), "{error}");
        assert!(u32_field("gemini", &value, "count").is_err());
        assert_eq!(opt_str(&value, "id"), None);
    }
}
