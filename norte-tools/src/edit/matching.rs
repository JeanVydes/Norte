//! Matching a block against the file: exact, whitespace-tolerant and fuzzy.

use super::{
    AMBIGUOUS_CONTEXT_LINES, Budget, Candidate, EditFailure, EditFailureReason, EditLimits,
    EditMatch, EditSpec, MAX_ANCHORS, MAX_OCCURRENCES, MatchKind, MatchResult, Ordering,
    REPORTED_SNIPPETS, Snippet, as_f64, eol_at, line_of, line_starts, line_texts,
    normalize_newlines, normalized_block, normalized_source, reindent, scored_similarity, snippet,
    splice_lines,
};

/// Applies one edit in place: exactly one match or nothing at all, and a match
/// whose replacement is what the file already has there is refused, since an
/// edit that changes nothing is a mistake the model has to hear about.
///
/// The rejection is returned by value because it is the answer: a failure
/// carries the snippets the model reads to retry, and boxing it to satisfy a
/// size lint would put an allocation on the path of every failed edit.
pub(super) fn apply_one(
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

/// How far another window has to be from the best one before the executor is
/// willing to call the best one the block's home, when the match is by content
/// rather than by whitespace.
pub(super) const FUZZY_MARGIN: f64 = 0.02;

/// The fallback: compare whole lines with whitespace runs collapsed, so a block
/// off by indentation alone still lands (FR-TOOL-EDIT-3).
pub(super) fn fuzzy_apply(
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

/// The similarity a block needs to apply, read from the limits: a value that is
/// not a number leaves only exact matches, and one outside `0.0 ..= 1.0` is read
/// as `1.0`, the strict end. An unusable threshold can therefore make an edit
/// stricter or exact, never looser — a sloppy match is the failure that is
/// silent, and a refusal is the one the model can act on.
pub(super) fn threshold(limits: &EditLimits) -> Option<f64> {
    limits
        .fuzzy_threshold
        .filter(|threshold| threshold.is_finite())
        .map(|threshold| {
            if (0.0..=1.0).contains(&threshold) {
                threshold
            } else {
                1.0
            }
        })
}

/// Whether a window is as good as the best one in the executor's eyes: exactly
/// as good when the block's lines match up to whitespace, and within
/// [`FUZZY_MARGIN`] when the match is by content, where a hair's difference is
/// not grounds to prefer one place over another.
pub(super) fn is_near(best: f64, other: f64) -> bool {
    if best >= 1.0 {
        other >= 1.0
    } else {
        best - other <= FUZZY_MARGIN
    }
}

/// Every place `search` matches, up to a cap: a match has to be unique to
/// apply, so counting further than the cap only wastes work.
///
/// The scan steps one character past each hit rather than one match past it, so
/// two hits that overlap are two places: `aa` in `aaa` is not a unique match,
/// and treating it as one would apply an edit the file cannot say is the one
/// meant (FR-TOOL-EDIT-4).
pub(super) fn occurrences(content: &str, search: &str) -> Vec<usize> {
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

/// The regions a failure shows: the closest ones first, at most
/// [`REPORTED_SNIPPETS`] of them, and a region that would render exactly like
/// one already shown is dropped — a short file pulls several candidate windows
/// onto the same lines, and the model needs that region once, not once per
/// window (FR-TOOL-EDIT-4).
pub(super) fn shown_snippets(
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
pub(super) fn every_snippet(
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

pub(super) fn ambiguous(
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

pub(super) fn no_match(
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
pub(super) fn unchanged(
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

/// Scores the windows the block could start at, best first, and reports how many
/// plausible starts the file has in total.
///
/// Windows are anchored on the block's first and last line: those two
/// comparisons alone find the block boundaries when only whitespace differs, so
/// the common case never pays for an edit-distance pass per line. The count is
/// what the caller uses to refuse a block whose boundaries are everywhere
/// (FR-TOOL-EDIT-4). When nothing is anchored, the lines closest to the block's
/// first line are tried, each with a length band that a line unable to reach
/// `floor` cannot pass, and every comparison is charged to the call's budget, so
/// a block that belongs nowhere is refused rather than compared with the file
/// until the runtime gives up.
pub(super) fn candidates(
    source: &[(usize, String)],
    block: &[String],
    floor: Option<f64>,
    budget: &Budget,
) -> (usize, Vec<Candidate>) {
    let Some((first, last)) = block.first().zip(block.last()) else {
        return (0, Vec::new());
    };
    let size = block.len();
    let mut starts: Vec<usize> = source
        .iter()
        .enumerate()
        .filter(|(index, (_, line))| {
            line == first
                && index.saturating_add(size) <= source.len()
                && source
                    .get(index.saturating_add(size).saturating_sub(1))
                    .is_some_and(|(_, candidate)| candidate == last)
        })
        .map(|(index, _)| index)
        .collect();
    if starts.is_empty() {
        starts = nearest_lines(source, first, floor, budget);
    }
    starts.retain(|start| start.saturating_add(size) <= source.len());

    let wanted = block.join("\n");
    let scored: Vec<Candidate> = starts
        .iter()
        .take(MAX_ANCHORS)
        .filter_map(|start| {
            let window = source.get(*start..start.saturating_add(size))?;
            Some(Candidate {
                score: scored_similarity(budget, &join_lines(window), &wanted)?,
                first: window.first()?.0,
                last: window.last()?.0,
                start: *start,
            })
        })
        .collect();
    let mut scored = if scored.is_empty() {
        whole_file(source, &wanted, budget).into_iter().collect()
    } else {
        scored
    };
    scored.sort_by(|left, right| {
        right
            .score
            .partial_cmp(&left.score)
            .unwrap_or(Ordering::Equal)
            .then(left.first.cmp(&right.first))
    });
    (starts.len(), scored)
}

/// The lines whose text is closest to the block's first line, used when nothing
/// matches it.
///
/// A line can only reach `floor` against the anchor if its length is close
/// enough — the distance between two texts is at least the difference in their
/// lengths, and the similarity is measured against the longer of the two — so
/// the length decides which lines are worth a comparison at all, and the
/// comparison itself is charged to the call's budget.
pub(super) fn nearest_lines(
    source: &[(usize, String)],
    anchor: &str,
    floor: Option<f64>,
    budget: &Budget,
) -> Vec<usize> {
    let anchor_chars = anchor.chars().count();
    let mut scored: Vec<(f64, usize)> = source
        .iter()
        .enumerate()
        .filter(|(_, (_, line))| within_reach(line, anchor_chars, floor))
        .filter_map(|(index, (_, line))| Some((scored_similarity(budget, line, anchor)?, index)))
        .collect();
    scored.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(Ordering::Equal)
            .then(left.1.cmp(&right.1))
    });
    scored
        .into_iter()
        .take(MAX_ANCHORS)
        .map(|(_, index)| index)
        .collect()
}

/// Whether a line is close enough in length to reach the similarity floor at
/// all, checked in both directions: a much shorter line is as far from the
/// anchor as a much longer one.
pub(super) fn within_reach(line: &str, anchor: usize, floor: Option<f64>) -> bool {
    let chars = line.chars().count();
    let Some(floor) = floor else {
        return chars <= anchor.saturating_mul(2).max(8);
    };
    let allowed = (1.0 - floor) * as_f64(chars.max(anchor));
    as_f64(chars.abs_diff(anchor)) <= allowed + 1.0
}

/// A file with fewer lines than the block: showing the whole of it is more
/// useful than showing nothing.
pub(super) fn whole_file(
    source: &[(usize, String)],
    wanted: &str,
    budget: &Budget,
) -> Option<Candidate> {
    let first = source.first()?.0;
    let last = source.last()?.0;
    Some(Candidate {
        score: scored_similarity(budget, &join_lines(source), wanted)?,
        first,
        last,
        start: 0,
    })
}

pub(super) fn join_lines(lines: &[(usize, String)]) -> String {
    lines
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}
