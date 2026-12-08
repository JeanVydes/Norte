//! Folding a replacement fragment into what a token already holds.
//!
//! A vendor sends a call's id in one chunk and its opaque material in another,
//! both as replacements. Keeping only the last one would erase the first, so a
//! replacement is a merge field by field: the fragment wins where it names a
//! field, and everything else stays.

use norte_core::{ContinuityToken, Result};
use serde_json::Value;

/// A token's payload with a replacement fragment folded in.
///
/// Both sides are vendor `JSON` objects, so a replace is a merge field by
/// field: the fragment wins where it names a field, and everything the base
/// carried stays. Two payloads that are not objects cannot be merged, and then
/// the fragment is the whole answer, which is what a replace means.
pub(super) fn merged(base: Option<&ContinuityToken>, fragment: &[u8]) -> Result<Vec<u8>> {
    let Some(base) = base else {
        return Ok(fragment.to_vec());
    };
    let base: Value = serde_json::from_slice(base.payload())?;
    let fragment: Value = serde_json::from_slice(fragment)?;
    match (base, fragment) {
        (Value::Object(mut fields), Value::Object(added)) => {
            fields.extend(added);
            Ok(serde_json::to_vec(&Value::Object(fields))?)
        }
        (_, fragment) => Ok(serde_json::to_vec(&fragment)?),
    }
}
