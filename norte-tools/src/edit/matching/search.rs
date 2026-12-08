//! Matching a block against the file: scoring the windows a block could live in.

use std::cmp::Ordering;

use super::super::engine::{Budget, Candidate};
use super::super::matching::MAX_ANCHORS;
use super::super::textual::{as_f64, scored_similarity};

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
pub(crate) fn candidates(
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
pub(crate) fn nearest_lines(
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
pub(crate) fn within_reach(line: &str, anchor: usize, floor: Option<f64>) -> bool {
    let chars = line.chars().count();
    let Some(floor) = floor else {
        return chars <= anchor.saturating_mul(2).max(8);
    };
    let allowed = (1.0 - floor) * as_f64(chars.max(anchor));
    as_f64(chars.abs_diff(anchor)) <= allowed + 1.0
}

/// A file with fewer lines than the block: showing the whole of it is more
/// useful than showing nothing.
pub(crate) fn whole_file(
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

pub(crate) fn join_lines(lines: &[(usize, String)]) -> String {
    lines
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}
