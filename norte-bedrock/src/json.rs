//! The small pieces of the wire bodies: merging what arrives in parts, and
//! writing bytes the way `Converse` takes them.
//!
//! The bodies are AWS's own objects, so `serde_json::Value` is the honest
//! representation at this boundary, and the payloads that arrive over several
//! frames are folded here rather than in the decoder.

use norte_core::{Error, Result};
use serde_json::Value;

/// Merges a later wire object into an earlier one.
///
/// `Bedrock` may spread one record over several frames, so a later value
/// replaces an earlier one and two objects merge field by field.
pub(crate) fn merge(into: &mut Value, from: &Value) {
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

/// Encodes bytes as standard base64.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Decodes standard base64 into bytes.
///
/// # Errors
///
/// Returns a codec error when the input is not valid base64.
pub(crate) fn base64_decode(text: &str) -> Result<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|error| Error::Codec(format!("bedrock wire: invalid base64: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        let bytes = b"\x00\xffopaque";
        assert_eq!(base64_decode(&base64_encode(bytes)).expect("decode"), bytes);
        assert!(base64_decode("not base64!").is_err());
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
}
