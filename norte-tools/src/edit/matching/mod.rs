//! Matching a block against the file: exact, whitespace-tolerant and fuzzy.

mod exact;
mod fuzzy;
mod occurrences;
mod search;
mod snippets;
mod threshold;

/// Matches scanned before a search counts as common rather than unique.
pub(crate) const MAX_OCCURRENCES: usize = 32;
/// Windows scored before a fallback is refused as ambiguous.
pub(crate) const MAX_ANCHORS: usize = 16;
/// Regions reported in a failure.
pub(crate) const REPORTED_SNIPPETS: usize = 5;
/// Extra context around repeated exact matches, where the surrounding code can
/// tell the occurrences apart.
pub(crate) const AMBIGUOUS_CONTEXT_LINES: usize = 8;

pub(crate) use exact::apply_one;
