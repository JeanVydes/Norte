//! The lines a request selects: the window, the pattern scan and the context.

use super::{ReadLimits, ReadRequest, Regex, Row, Selection};

pub(super) fn window(total: usize, request: &ReadRequest) -> Option<(usize, usize)> {
    let last = total.checked_sub(1)?;
    if let Some(lines) = &request.lines {
        if lines.start > total {
            return None;
        }
        let first = lines.start.saturating_sub(1);
        let end = lines
            .end
            .map_or(last, |end| end.saturating_sub(1).min(last));
        return Some((first, end.max(first)));
    }
    if let Some(tail) = request.tail {
        return Some((last.saturating_sub(tail.saturating_sub(1)), last));
    }
    Some((0, last))
}

/// Which lines the request selects (FR-TOOL-READ-5).
pub(super) fn select(
    text: &str,
    request: &ReadRequest,
    pattern: Option<&Regex>,
    limits: &ReadLimits,
    total_lines: usize,
) -> Selection {
    let Some((first, last)) = window(total_lines, request) else {
        return Selection::default();
    };
    // Each rendered row needs at least one byte. Do not keep a larger
    // candidate index than the text could possibly contain.
    let row_budget = limits.max_lines.max(1).min(limits.max_output_bytes.max(1));
    let Some(pattern) = pattern else {
        return plain_selection(first, last, row_budget);
    };

    let ceiling = limits.max_matches.max(1);
    let cap = request
        .max_matches
        .unwrap_or(ceiling)
        .clamp(1, ceiling)
        .min(row_budget);
    let mut context_end = last;
    let mut hits = Vec::new();
    let mut first_excluded = None;
    let mut selected = 0usize;
    for (index, line) in lines_between(text, first, last) {
        // An inverted request selects what the pattern leaves alone.
        if selects(pattern, line, request) {
            selected = selected.saturating_add(1);
            // Context may include matches beyond a narrower request, but never
            // beyond the operator ceiling. Keep counting for the full total.
            if selected > ceiling {
                context_end = context_end.min(index.saturating_sub(1));
            }
            if hits.len() < cap {
                hits.push(index);
            } else {
                first_excluded.get_or_insert(index);
            }
        }
    }
    let context = request.context.unwrap_or(0);
    let (rows, omitted) = expand(&hits, context, first, context_end, row_budget);
    let after_rows = rows.last().map_or(first, |row| row.index.saturating_add(1));
    let omitted_match_rows = first_excluded.and_then(|hit| {
        let start = hit.saturating_sub(context).max(after_rows);
        let end = hit.saturating_add(context).min(last);
        (start <= end).then_some(start)
    });
    Selection {
        rows,
        selected,
        next_start: [omitted, omitted_match_rows]
            .into_iter()
            .flatten()
            .min()
            .map(|index| index.saturating_add(1)),
    }
}

pub(super) fn selects(pattern: &Regex, line: &str, request: &ReadRequest) -> bool {
    pattern.is_match(line) != request.invert
}

/// Identifies resumable boundaries in increasing order, using 1-based rows.
/// A trailing context line survives re-windowing only if a match in the
/// remaining window also selects it. Look for that match without storing a
/// second index or scanning again for each possible boundary.
pub(super) fn checkpoints<'a>(
    text: &'a str,
    request: &'a ReadRequest,
    pattern: Option<&'a Regex>,
    total_lines: usize,
) -> impl FnMut(usize) -> bool + 'a {
    let context = request.context.unwrap_or(0);
    let mut matches = window(total_lines, request)
        .into_iter()
        .flat_map(move |(first, last)| lines_between(text, first, last))
        .filter_map(move |(index, line)| {
            pattern
                .filter(|regex| selects(regex, line, request))
                .map(|_| index)
        })
        .peekable();
    move |number| {
        if pattern.is_none() || context == 0 {
            return true;
        }
        let start = number.saturating_sub(1);
        while matches.next_if(|index| *index < start).is_some() {}
        matches
            .peek()
            .is_some_and(|index| *index <= start.saturating_add(context))
    }
}

/// A read with no pattern: a contiguous run of lines, which the output caps may
/// still cut short.
pub(super) fn plain_selection(first: usize, last: usize, max_lines: usize) -> Selection {
    let width = last.saturating_sub(first).saturating_add(1);
    let take = max_lines.min(width);
    Selection {
        rows: (first..first.saturating_add(take))
            .map(|index| Row {
                index,
                matched: true,
            })
            .collect(),
        selected: width,
        next_start: (width > take).then_some(first.saturating_add(take).saturating_add(1)),
    }
}

/// The rows the selected lines need: each one, plus `context` lines on either
/// side, kept inside the window and inside `budget` rows. The lines are visited
/// in order, so the rows are in order too and each one appears once; the second
/// return identifies the first omitted row, if any (FR-TOOL-READ-4).
pub(super) fn expand(
    hits: &[usize],
    context: usize,
    first: usize,
    last: usize,
    budget: usize,
) -> (Vec<Row>, Option<usize>) {
    let mut rows: Vec<Row> = Vec::new();
    let mut cursor = first;
    let mut omitted = None;
    for &hit in hits {
        if omitted.is_some() {
            break;
        }
        let end = hit.saturating_add(context).min(last);
        if cursor <= end {
            let start = cursor.max(hit.saturating_sub(context));
            for index in start..=end {
                if rows.len() == budget {
                    omitted = Some(index);
                    break;
                }
                rows.push(Row {
                    index,
                    matched: false,
                });
            }
            cursor = end.saturating_add(1);
        }
    }
    for &hit in hits {
        if let Ok(position) = rows.binary_search_by_key(&hit, |row| row.index) {
            if let Some(row) = rows.get_mut(position) {
                row.matched = true;
            }
        }
    }
    (rows, omitted)
}

/// The lines of a text with their 0-based index, from `first` to `last`. A
/// file's line index costs sixteen bytes a line — a newline-only file is
/// seventeen times its size — so the lines are walked, never all held at once
/// (FR-TOOL-READ-4).
pub(super) fn lines_between(
    text: &str,
    first: usize,
    last: usize,
) -> impl Iterator<Item = (usize, &str)> {
    text.lines()
        .enumerate()
        .skip(first)
        .take(last.saturating_sub(first).saturating_add(1))
}

/// How many lines a text holds, terminators not counted.
pub(super) fn count_lines(text: &str) -> usize {
    text.lines().count()
}
