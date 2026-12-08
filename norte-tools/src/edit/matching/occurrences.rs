//! Matching a block against the file: every place a search matches.

use super::MAX_OCCURRENCES;

/// Every place `search` matches, up to a cap: a match has to be unique to
/// apply, so counting further than the cap only wastes work.
///
/// The scan steps one character past each hit rather than one match past it, so
/// two hits that overlap are two places: `aa` in `aaa` is not a unique match,
/// and treating it as one would apply an edit the file cannot say is the one
/// meant (FR-TOOL-EDIT-4).
pub(crate) fn occurrences(content: &str, search: &str) -> Vec<usize> {
    let mut offsets = Vec::new();
    let mut from = 0usize;
    while let Some(relative) = content.get(from..).and_then(|rest| rest.find(search)) {
        let offset = from.saturating_add(relative);
        offsets.push(offset);
        if offsets.len() > MAX_OCCURRENCES {
            break;
        }
        let step = content
            .get(offset..)
            .and_then(|rest| rest.chars().next())
            .map_or(1, char::len_utf8);
        from = offset.saturating_add(step);
    }
    offsets
}
