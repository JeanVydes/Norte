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
    let Some(pattern) = pattern else {
        return plain_selection(first, last, limits.max_lines.max(1));
    };

    let ceiling = limits.max_matches.max(1);
    let cap = request.max_matches.unwrap_or(ceiling).clamp(1, ceiling);
    let mut context_end = last;
    let mut hits = Vec::new();
    let mut selected = 0usize;
    for (index, line) in lines_between(text, first, last) {
        // An inverted request selects what the pattern leaves alone.
        if pattern.is_match(line) != request.invert {
            selected = selected.saturating_add(1);
            // Context may include matches beyond a narrower request, but never
            // beyond the operator ceiling. Keep counting for the full total.
            if selected > ceiling {
                context_end = context_end.min(index.saturating_sub(1));
            }
            if hits.len() < cap {
                hits.push(index);
            }
        }
    }
    let (rows, bounded) = expand(
        &hits,
        request.context.unwrap_or(0),
        first,
        context_end,
        limits.max_lines.max(1),
    );
    Selection {
        rows,
        selected,
        capped: selected > hits.len() || bounded,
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
        capped: width > take,
    }
}

/// The rows the selected lines need: each one, plus `context` lines on either
/// side, kept inside the window and inside `budget` rows. The lines are visited
/// in order, so the rows are in order too and each one appears once; the second
/// return says the budget left rows out (FR-TOOL-READ-4).
pub(super) fn expand(
    hits: &[usize],
    context: usize,
    first: usize,
    last: usize,
    budget: usize,
) -> (Vec<Row>, bool) {
    let mut rows: Vec<Row> = Vec::new();
    let mut cursor = first;
    let mut bounded = false;
    for &hit in hits {
        if bounded {
            break;
        }
        let end = hit.saturating_add(context).min(last);
        if cursor <= end {
            let start = cursor.max(hit.saturating_sub(context));
            for index in start..=end {
                if rows.len() == budget {
                    bounded = true;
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
    (rows, bounded)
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
