//! Folding a replacement fragment into what a token already holds.
//!
//! A vendor sends a call's id in one chunk and its opaque material in another,
//! both as replacements. Keeping only the last one would erase the first, so a
//! replacement merges field by field: the fragment wins where it names a field,
//! and everything else stays. Independent reasoning blocks never meet here,
//! because each one carries its own part index and so its own token.

use norte_core::{ContinuityToken, Result};
use serde_json::Value;

/// A token's payload with a replacement fragment folded in.
pub(super) fn merged(base: Option<&ContinuityToken>, fragment: &[u8]) -> Result<Vec<u8>> {
    let Some(base) = base else {
        return Ok(fragment.to_vec());
    };
    let base: Value = serde_json::from_slice(base.payload())?;
    let fragment: Value = serde_json::from_slice(fragment)?;
    match (base, fragment) {
        (Value::Object(mut fields), Value::Object(added)) => {
            for (key, value) in added {
                let folded = match fields.remove(&key) {
                    Some(held) => fold(held, value),
                    None => value,
                };
                fields.insert(key, folded);
            }
            Ok(serde_json::to_vec(&Value::Object(fields))?)
        }
        // A scalar (or a shape change): the fragment is what the vendor last
        // said about it.
        (_, fragment) => Ok(serde_json::to_vec(&fragment)?),
    }
}

/// The held value with the fragment folded into it.
fn fold(held: Value, fragment: Value) -> Value {
    match (held, fragment) {
        (Value::Object(mut fields), Value::Object(added)) => {
            for (key, value) in added {
                let folded = match fields.remove(&key) {
                    Some(inner) => fold(inner, value),
                    None => value,
                };
                fields.insert(key, folded);
            }
            Value::Object(fields)
        }
        (_, fragment) => fragment,
    }
}
