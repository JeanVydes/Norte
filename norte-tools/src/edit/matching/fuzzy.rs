//! Matching a block against the file: the whitespace-tolerant and fuzzy fallback.

use super::super::engine::{Budget, Candidate, MatchResult};
use super::super::matching::MAX_ANCHORS;
use super::super::textual::{
    line_texts, normalized_block, normalized_source, reindent, splice_lines,
};
use super::super::types::{
    EditFailure, EditFailureReason, EditLimits, EditMatch, EditSpec, MatchKind,
};
use super::search::candidates;
use super::snippets::{no_match, shown_snippets, unchanged};
use super::threshold::is_near;
use super::threshold::threshold;

/// How far another window has to be from the best one before the executor is
/// willing to call the best one the block's home, when the match is by content
/// rather than by whitespace.
pub(crate) const FUZZY_MARGIN: f64 = 0.02;

/// The fallback: compare whole lines with whitespace runs collapsed, so a block
/// off by indentation alone still lands (FR-TOOL-EDIT-3).
pub(crate) fn fuzzy_apply(
    content: &mut String,
    index: usize,
    spec: &EditSpec,
    limits: &EditLimits,
    budget: &Budget,
) -> MatchResult {
    let block = normalized_block(&spec.old);
    let floor = threshold(limits);
    if block.is_empty() {
        return Err(no_match(index, &spec.old, None, Vec::new()));
    }
    let source = normalized_source(content);
    let (found, windows) = candidates(&source, &block, floor, budget);
    let Some(best) = windows.first().copied() else {
        return Err(no_match(index, &spec.old, None, Vec::new()));
    };
    let near: Vec<Candidate> = windows
        .iter()
        .copied()
        .filter(|window| is_near(best.score, window.score))
        .collect();
    let reached = floor.is_some_and(|threshold| best.score >= threshold);
    if !reached || near.len() > 1 || found > MAX_ANCHORS {
        let reason = if reached {
            EditFailureReason::Ambiguous
        } else {
            EditFailureReason::NoMatch
        };
        let spans: Vec<(usize, usize)> = (if reached && found <= MAX_ANCHORS {
            &near
        } else {
            &windows
        })
        .iter()
        .map(|window| (window.first, window.last))
        .collect();
        let lines = line_texts(content);
        let candidates = shown_snippets(&spans, &lines, limits.context_lines);
        return Err(EditFailure {
            edit: index,
            reason,
            search_lines: block.len(),
            occurrences: if reached { found.max(near.len()) } else { 0 },
            asked_occurrence: None,
            confidence: Some(best.score),
            candidates,
        });
    }

    let replacement = reindent(content, &source, &best, &spec.old, &spec.new);
    if !splice_lines(content, best.first, best.last, &replacement) {
        return Err(unchanged(
            content,
            index,
            spec,
            (best.first, best.last),
            Some(best.score),
            limits,
        ));
    }
    Ok(EditMatch {
        edit: index,
        kind: if best.score >= 1.0 {
            MatchKind::Whitespace
        } else {
            MatchKind::Fuzzy
        },
        start_line: best.first.saturating_add(1),
        end_line: best.last.saturating_add(1),
        confidence: best.score,
    })
}
