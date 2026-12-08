//! Matching a block against the file: the exact match, and the occurrence the file does not have.

use super::super::engine::{Budget, MatchResult};
use super::super::textual::{
    eol_at, line_of, line_starts, line_texts, normalize_newlines, normalized_block,
};
use super::super::types::{
    EditFailure, EditFailureReason, EditLimits, EditMatch, EditSpec, MatchKind,
};
use super::fuzzy::fuzzy_apply;
use super::occurrences::occurrences;
use super::snippets::{ambiguous, shown_snippets, unchanged};

/// Applies one edit in place: exactly one match or nothing at all, and a match
/// whose replacement is what the file already has there is refused, since an
/// edit that changes nothing is a mistake the model has to hear about.
///
/// The rejection is returned by value because it is the answer: a failure
/// carries the snippets the model reads to retry, and boxing it to satisfy a
/// size lint would put an allocation on the path of every failed edit.
pub(crate) fn apply_one(
    content: &mut String,
    index: usize,
    spec: &EditSpec,
    limits: &EditLimits,
    budget: &Budget,
) -> MatchResult {
    let offsets = occurrences(content, &spec.old);
    let starts = line_starts(content);
    // A block that matches several times may name which one it means. That is
    // the whole answer to "two identical lines and no way to tell them apart":
    // the file numbers them, so the request can too.
    if let Some(nth) = spec.occurrence {
        let Some(offset) = offsets.get(nth.wrapping_sub(1)).copied() else {
            return Err(occurrence_out_of_range(
                content, index, spec, &offsets, &starts, limits,
            ));
        };
        let end = offset.saturating_add(spec.old.len());
        let first = line_of(&starts, offset);
        let last = line_of(&starts, end.saturating_sub(1));
        let replacement = normalize_newlines(&spec.new, eol_at(content, offset));
        if content.get(offset..end) == Some(replacement.as_str()) {
            return Err(unchanged(content, index, spec, (first, last), None, limits));
        }
        content.replace_range(offset..end, &replacement);
        return Ok(EditMatch {
            edit: index,
            kind: MatchKind::Exact,
            start_line: first.saturating_add(1),
            end_line: last.saturating_add(1),
            confidence: 1.0,
        });
    }
    match offsets.as_slice() {
        [] => fuzzy_apply(content, index, spec, limits, budget),
        [offset] => {
            let end = offset.saturating_add(spec.old.len());
            let first = line_of(&starts, *offset);
            let last = line_of(&starts, end.saturating_sub(1));
            let replacement = normalize_newlines(&spec.new, eol_at(content, *offset));
            if content.get(*offset..end) == Some(replacement.as_str()) {
                return Err(unchanged(content, index, spec, (first, last), None, limits));
            }
            content.replace_range(*offset..end, &replacement);
            Ok(EditMatch {
                edit: index,
                kind: MatchKind::Exact,
                start_line: first.saturating_add(1),
                end_line: last.saturating_add(1),
                confidence: 1.0,
            })
        }
        _ => Err(ambiguous(content, &starts, index, spec, &offsets, limits)),
    }
}
/// The failure for an `occurrence` the file does not have.
///
/// The count is the useful part: a request that asked for the fourth of three
/// needs to be told there are three, and where they are.
pub(super) fn occurrence_out_of_range(
    content: &str,
    index: usize,
    spec: &EditSpec,
    offsets: &[usize],
    starts: &[usize],
    limits: &EditLimits,
) -> EditFailure {
    let lines = line_texts(content);
    let spans: Vec<(usize, usize)> = offsets
        .iter()
        .map(|offset| {
            (
                line_of(starts, *offset),
                line_of(
                    starts,
                    offset.saturating_add(spec.old.len()).saturating_sub(1),
                ),
            )
        })
        .collect();
    EditFailure {
        edit: index,
        reason: EditFailureReason::NoSuchOccurrence,
        search_lines: normalized_block(&spec.old).len(),
        occurrences: offsets.len(),
        // What was asked for, not what there is: the message has to say both, or
        // it cannot say why the number is wrong.
        asked_occurrence: spec.occurrence,
        confidence: None,
        candidates: shown_snippets(&spans, &lines, limits.context_lines),
    }
}
