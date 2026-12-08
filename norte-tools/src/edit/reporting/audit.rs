//! The audit trail of one edit.

use super::super::types::{EditOutcome, MatchKind};

/// Records what an edit did where a trail can find it: the versions it worked
/// from and left, and — since a fallback is the one thing here the model did not
/// ask for — how many edits landed without an exact match and how close the
/// loosest of them was.
pub(crate) fn audit(outcome: &EditOutcome) {
    let approximate = outcome
        .matches
        .iter()
        .filter(|entry| entry.kind != MatchKind::Exact)
        .count();
    let loose = outcome
        .matches
        .iter()
        .map(|entry| entry.confidence)
        .reduce(f64::min);
    tracing::info!(
        target: "norte.audit",
        tool = "edit",
        code = ?outcome.code,
        path = %outcome.path.display(),
        written = outcome.written,
        applied = outcome.matches.len(),
        approximate,
        loose_confidence = loose,
        before_digest = %outcome.before_digest,
        content_digest = %outcome.content_digest,
        request_digest = %outcome.request_digest,
        "file edited"
    );
}
