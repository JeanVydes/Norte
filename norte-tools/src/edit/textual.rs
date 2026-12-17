//! Line arithmetic over a text: endings, indentation and line indexes.

use std::ops::Range;

use super::engine::{Budget, MatchError};

/// Splice one rendered replacement. Offsets come from the matched input.
pub(super) fn replace(
    content: &mut String,
    range: Range<usize>,
    replacement: &str,
    line_search: Option<&str>,
    ceiling: usize,
) -> Result<bool, MatchError> {
    // A String cannot address more than isize::MAX bytes, even with a larger
    // operator budget. Fail as a hard file bound rather than panicking.
    let ceiling = ceiling.min(isize::MAX.unsigned_abs());
    let removed = content
        .get(range.clone())
        .ok_or(MatchError::FileSize(ceiling))?;
    let unchanged = content.len().saturating_sub(removed.len());
    let available = ceiling
        .checked_sub(unchanged)
        .ok_or(MatchError::FileSize(ceiling))?;
    let eol = eol_at(content, range.start);
    // A line match moves the search block's indentation onto the first actual
    // source line and preserves its last terminator. Byte-exact edits do neither.
    let shift = line_search
        .and_then(|search| {
            let from = search.lines().find(|line| !line.trim().is_empty())?;
            let to = removed.lines().next()?;
            Some((indentation(from), indentation(to)))
        })
        .filter(|(from, to)| from != to);
    let preserve_eol = line_search.is_some()
        && removed.ends_with('\n')
        && !replacement.is_empty()
        && !replacement.ends_with('\n');
    let mut len = 0usize;
    visit(replacement, eol, shift, preserve_eol, |piece| {
        len = len.checked_add(piece.len()).filter(|n| *n <= available)?;
        Some(())
    })
    .ok_or(MatchError::FileSize(ceiling))?;
    // The first pass counts exactly what this second pass copies. Neither
    // indentation expansion nor CRLF normalization creates an unbounded scratch.
    let mut rendered = String::new();
    rendered
        .try_reserve_exact(len)
        .map_err(MatchError::Allocation)?;
    visit(replacement, eol, shift, preserve_eol, |piece| {
        rendered.push_str(piece);
        Some(())
    })
    .ok_or(MatchError::FileSize(ceiling))?;
    if removed == rendered {
        return Ok(false);
    }
    content
        .try_reserve(rendered.len().saturating_sub(removed.len()))
        .map_err(MatchError::Allocation)?;
    content.replace_range(range, &rendered);
    Ok(true)
}

fn visit(
    replacement: &str,
    eol: &str,
    shift: Option<(&str, &str)>,
    preserve_eol: bool,
    mut emit: impl FnMut(&str) -> Option<()>,
) -> Option<()> {
    for piece in replacement.split_inclusive('\n') {
        let (body, term) = split_terminator(piece);
        if let Some((from, to)) = shift.filter(|_| !body.trim_start().is_empty()) {
            let mut rest = indentation(body);
            if from.is_empty() {
                emit(to)?;
            } else {
                while let Some(after) = rest.strip_prefix(from) {
                    emit(to)?;
                    rest = after;
                }
            }
            emit(rest)?;
            emit(body.trim_start())?;
        } else {
            emit(body)?;
        }
        if !term.is_empty() {
            emit(if eol == "\n" { term } else { eol })?;
        }
    }
    if preserve_eol {
        emit(eol)?;
    }
    Some(())
}

/// The terminator the line that contains `offset` ends with, and the file's own
/// rule when that line has none at all (an unterminated last line).
///
/// A file with mixed endings is not rewritten to one of them: only the text an
/// edit puts in takes a terminator, and it takes the one the line it lands on
/// already uses, so one stray CRLF elsewhere in the file cannot spread through
/// every inserted line (FR-TOOL-FILE-2).
pub(super) fn eol_at(content: &str, offset: usize) -> &'static str {
    let Some(position) = content.get(offset..).and_then(|rest| rest.find('\n')) else {
        return eol_of(content);
    };
    let newline = offset.saturating_add(position);
    if content.as_bytes().get(newline.saturating_sub(1)) == Some(&b'\r') {
        "\r\n"
    } else {
        "\n"
    }
}

/// The terminator most of the file's lines use, for the one line an edit lands
/// on that has no terminator of its own to copy.
pub(super) fn eol_of(content: &str) -> &'static str {
    let crlf = content.matches("\r\n").count();
    let lf = content.matches('\n').count().saturating_sub(crlf);
    if crlf > lf { "\r\n" } else { "\n" }
}

/// The leading whitespace of a line, which is what indentation is.
pub(super) fn indentation(line: &str) -> &str {
    let width = line.len().saturating_sub(line.trim_start().len());
    line.get(..width).unwrap_or_default()
}

/// A piece of text and the terminator that ends it.
pub(super) fn split_terminator(piece: &str) -> (&str, &str) {
    match piece.strip_suffix('\n') {
        Some(body) => match body.strip_suffix('\r') {
            Some(body) => (body, "\r\n"),
            None => (body, "\n"),
        },
        None => (piece, ""),
    }
}

/// Byte offset of the start of every line, plus one past the end of the text.
pub(super) fn line_starts(content: &str) -> Vec<usize> {
    let mut starts = vec![0_usize];
    for (offset, byte) in content.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(offset.saturating_add(1));
        }
    }
    starts
}

/// The 0-based line that contains `offset`.
pub(super) fn line_of(starts: &[usize], offset: usize) -> usize {
    match starts.binary_search(&offset) {
        Ok(index) => index,
        Err(index) => index.saturating_sub(1),
    }
}

pub(super) fn line_texts(content: &str) -> Vec<&str> {
    content.lines().collect()
}

/// Every non-blank line of the file, normalised, with its 0-based line number.
pub(super) fn normalized_source(content: &str) -> Vec<(usize, String)> {
    content
        .lines()
        .enumerate()
        .map(|(number, line)| (number, normalize_line(line)))
        .filter(|(_, normalized)| !normalized.is_empty())
        .collect()
}

pub(super) fn normalized_block(text: &str) -> Vec<String> {
    text.lines()
        .map(normalize_line)
        .filter(|line| !line.is_empty())
        .collect()
}

/// Collapses whitespace runs to a single space: two lines that differ only in
/// indentation or in the spacing between tokens become the same string.
pub(super) fn normalize_line(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn similarity(left: &str, right: &str) -> f64 {
    let distance = levenshtein(left, right);
    let longest = left.chars().count().max(right.chars().count()).max(1);
    1.0 - as_f64(distance) / as_f64(longest)
}

/// The similarity of two texts, when the call can still pay for comparing them:
/// a comparison the budget cannot afford is not made at all, and the window it
/// was for is left out of the report rather than scored approximately.
pub(super) fn scored_similarity(budget: &Budget, left: &str, right: &str) -> Option<f64> {
    if !budget.charge(left.len().saturating_mul(right.len())) {
        return None;
    }
    Some(similarity(left, right))
}

/// Levenshtein distance over two character sequences, one row at a time:
/// `previous[column]` is the distance for the row above, so the whole matrix
/// never has to be materialized.
pub(super) fn levenshtein(left: &str, right: &str) -> usize {
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0_usize; right.len().saturating_add(1)];
    for (row, left_char) in left.chars().enumerate() {
        if let Some(first) = current.first_mut() {
            *first = row.saturating_add(1);
        }
        for (column, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != *right_char);
            let Some(above) = previous
                .get(column)
                .zip(previous.get(column.saturating_add(1)))
            else {
                continue;
            };
            let diagonal = above.0.saturating_add(cost);
            let vertical = above.1.saturating_add(1);
            let horizontal = current
                .get(column)
                .map_or(usize::MAX, |value| value.saturating_add(1));
            if let Some(cell) = current.get_mut(column.saturating_add(1)) {
                *cell = diagonal.min(vertical).min(horizontal);
            }
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous.get(right.len()).copied().unwrap_or_default()
}

/// `usize as f64` is a precision-loss cast and the lint policy forbids them, so
/// the conversion is explicit and saturating.
pub(super) fn as_f64(value: usize) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}
