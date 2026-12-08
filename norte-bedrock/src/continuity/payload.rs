//! What a continuity token holds, and how a later fragment folds into it.
//!
//! The payload is a small tagged `JSON` document, versioned by the token's
//! `schema_version`, and its fields are the vendor's own: the block is kept
//! whole because `Bedrock` requires the signed text and its signature
//! unmodified. A replacement fragment merges field by field, never as a whole
//! object, so a signature arriving after its text does not erase the text.

use norte_core::{Error, Result};
use serde_json::Value;

/// The opaque material one `Converse` block carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BedrockContinuityPayload {
    /// A reasoning block: its text, its signature and, when it was redacted,
    /// the encrypted bytes instead.
    Reasoning {
        /// The reasoning text, when it was visible.
        text: Option<String>,
        /// The vendor's signature over the text.
        signature: Option<String>,
        /// The encrypted reasoning, when the provider redacted it.
        redacted: Option<String>,
    },
    /// A tool call: the vendor id that its result must name.
    ToolUse {
        /// The vendor's id for the call.
        vendor_id: String,
    },
    /// A vendor payload this adapter does not model, kept verbatim: an open
    /// wire is never forced into a shape it does not have.
    Vendor(Value),
}

impl BedrockContinuityPayload {
    /// The payload of a document, known or kept verbatim.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the value cannot be re-encoded.
    pub fn from_value(value: &Value) -> Result<Self> {
        Self::decode(&serde_json::to_vec(value)?)
    }

    /// This payload as the bytes of a token.
    ///
    /// # Errors
    ///
    /// Returns a codec error when it cannot be serialized.
    pub fn encode(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&self.to_value())?)
    }

    /// The `JSON` document of this payload.
    #[must_use]
    pub fn to_value(&self) -> Value {
        match self {
            Self::Reasoning {
                text,
                signature,
                redacted,
            } => serde_json::json!({
                "kind": "reasoning",
                "text": text,
                "signature": signature,
                "redacted": redacted,
            }),
            Self::ToolUse { vendor_id } => serde_json::json!({
                "kind": "tool_use",
                "vendor_id": vendor_id,
            }),
            Self::Vendor(value) => value.clone(),
        }
    }

    /// The payload of `bytes`, which must be a document this adapter wrote.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the bytes are not such a document.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)?;
        let text = |field: &str| {
            value
                .get(field)
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        };
        match value.get("kind").and_then(Value::as_str) {
            Some("reasoning") => Ok(Self::Reasoning {
                text: text("text"),
                signature: text("signature"),
                redacted: text("redacted"),
            }),
            Some("tool_use") => Ok(Self::ToolUse {
                vendor_id: text("vendor_id").ok_or_else(|| {
                    Error::Codec("bedrock continuity: tool use without an id".to_owned())
                })?,
            }),
            // Anything else is the vendor's own material: kept, not judged.
            _ => Ok(Self::Vendor(value)),
        }
    }
}

/// A token's payload with a replacement fragment folded into it.
///
/// The fragment wins where it names a field and everything else stays: the
/// fields of one block arrive in separate deltas (text, then signature), and
/// the later one must not erase the earlier.
pub(super) fn merged(
    base: Option<&norte_core::ContinuityToken>,
    fragment: &[u8],
) -> Result<Vec<u8>> {
    let Some(base) = base else {
        return Ok(fragment.to_vec());
    };
    let held: Value = serde_json::from_slice(base.payload())?;
    let added: Value = serde_json::from_slice(fragment)?;
    let (Value::Object(mut fields), Value::Object(new)) = (held, added) else {
        return Ok(fragment.to_vec());
    };
    for (key, value) in new {
        let folded = match (fields.remove(&key), value) {
            // The text and the signature may arrive as fragments of the same
            // field, so a later one follows the earlier.
            (Some(Value::String(mut held)), Value::String(part))
                if matches!(key.as_str(), "text" | "signature") =>
            {
                held.push_str(&part);
                Value::String(held)
            }
            // Everything else is a whole value the vendor sent again: a
            // redacted block is base64, and concatenating two encodings is not
            // the same as concatenating the bytes they mean, so the later one
            // replaces rather than guesses.
            (_, value) => value,
        };
        fields.insert(key, folded);
    }
    Ok(serde_json::to_vec(&Value::Object(fields))?)
}
