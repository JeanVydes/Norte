//! Reading a dotted path out of a vendor object, and putting it back.
//!
//! A vendor nests its opaque material where it likes (`extra_content.google`),
//! and a replay has to restore it at the same place, so the path is both read
//! and rebuilt here.

use serde_json::Value;

/// The value a dotted `path` names inside `call`, rebuilt at the same place.
///
/// `extra_content.google.thought_signature` reads
/// `call["extra_content"]["google"]["thought_signature"]` and answers
/// `("extra_content", {"google": {"thought_signature": …}})`: the key the
/// vendor used at the top, and the value nested exactly as the path reads, so a
/// replay puts it back where it came from.
pub(super) fn camino(call: &Value, path: &str) -> Option<(String, Value)> {
    let mut segments = path.split('.');
    let first = segments.next()?;
    let mut cursor = call.get(first)?;
    let mut rest = Vec::new();
    for segment in segments {
        cursor = cursor.get(segment)?;
        rest.push(segment);
    }
    let mut value = cursor.clone();
    for segment in rest.into_iter().rev() {
        value = Value::Object(serde_json::Map::from_iter([(segment.to_owned(), value)]));
    }
    Some((first.to_owned(), value))
}
