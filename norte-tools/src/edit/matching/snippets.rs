//! Matching a block against the file: the failures a match produces, and the regions they show.

use super::super::matching::{AMBIGUOUS_CONTEXT_LINES, REPORTED_SNIPPETS};
use super::super::reporting::snippet::snippet;
use super::super::textual::{line_of, line_texts, normalized_block};
use super::super::types::{EditFailure, EditFailureReason, EditLimits, EditSpec, Snippet};

pub(crate) fn ambiguous(
    content: &str,
    starts: &[usize],
    index: usize,
    spec: &EditSpec,
    offsets: &[usize],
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
    // One entry per occurrence, and never folded together: two identical lines
    // are two choices, and showing them as one says the opposite.
    let candidates = every_snippet(
        &spans,
        &lines,
        limits.context_lines.max(AMBIGUOUS_CONTEXT_LINES),
    );
    EditFailure {
        edit: index,
        reason: EditFailureReason::Ambiguous,
        search_lines: normalized_block(&spec.old).len(),
        occurrences: offsets.len(),
        asked_occurrence: None,
        confidence: None,
        candidates,
    }
}

pub(crate) fn no_match(
    index: usize,
    search: &str,
    confidence: Option<f64>,
    candidates: Vec<Snippet>,
) -> EditFailure {
    EditFailure {
        edit: index,
        reason: EditFailureReason::NoMatch,
        search_lines: normalized_block(search).len(),
        occurrences: 0,
        asked_occurrence: None,
        confidence,
        candidates,
    }
}

/// The failure for an edit that found its place and would leave it as it was,
/// showing the lines it matched so the model can see what is already there.
pub(crate) fn unchanged(
    content: &str,
    index: usize,
    spec: &EditSpec,
    span: (usize, usize),
    confidence: Option<f64>,
    limits: &EditLimits,
) -> EditFailure {
    let lines = line_texts(content);
    EditFailure {
        edit: index,
        reason: EditFailureReason::Unchanged,
        search_lines: normalized_block(&spec.old).len(),
        occurrences: 1,
        asked_occurrence: None,
        confidence,
        candidates: shown_snippets(&[span], &lines, limits.context_lines),
    }
}
/// The regions a failure shows: the closest ones first, at most
/// [`REPORTED_SNIPPETS`] of them, and a region that would render exactly like
/// one already shown is dropped — a short file pulls several candidate windows
/// onto the same lines, and the model needs that region once, not once per
/// window (FR-TOOL-EDIT-4).
pub(crate) fn shown_snippets(
    spans: &[(usize, usize)],
    lines: &[&str],
    context: usize,
) -> Vec<Snippet> {
    let mut shown: Vec<Snippet> = Vec::new();
    for (first, last) in spans {
        let snippet = snippet(lines, *first, *last, context);
        if shown.contains(&snippet) {
            continue;
        }
        shown.push(snippet);
        if shown.len() == REPORTED_SNIPPETS {
            break;
        }
    }
    shown
}

/// The same, without dropping the ones that render alike.
///
/// Two occurrences that look identical are the case this exists for: the whole
/// question is which of them to change, and a report that folds them into one
/// has answered it wrong by saying there is one. Every one gets its own entry,
/// up to the cap, because they are choices rather than evidence.
pub(crate) fn every_snippet(
    spans: &[(usize, usize)],
    lines: &[&str],
    context: usize,
) -> Vec<Snippet> {
    spans
        .iter()
        .take(REPORTED_SNIPPETS)
        .map(|(first, last)| snippet(lines, *first, *last, context))
        .collect()
}
