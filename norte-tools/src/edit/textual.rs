//! Line arithmetic over a text: endings, indentation and line indexes.

use super::engine::{Budget, Candidate};

pub(super) fn splice_lines(
    content: &mut String,
    first: usize,
    last: usize,
    replacement: &str,
) -> bool {
    let starts = line_starts(content);
    let start = starts.get(first).copied().unwrap_or(content.len());
    let end = starts
        .get(last.saturating_add(1))
        .copied()
        .unwrap_or(content.len());
    let removed = content.get(start..end).unwrap_or_default();
    let terminated = removed.ends_with('\n');
    let mut text = replacement.to_owned();
    if terminated && !text.is_empty() && !text.ends_with('\n') {
        text.push_str(eol_at(content, start));
    }
    if removed == text {
        return false;
    }
    content.replace_range(start..end, &text);
    true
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

/// Rewrites a replacement's terminators to match the line it lands on, so an
/// edit never mixes endings into a file that uses CRLF.
pub(super) fn normalize_newlines(text: &str, eol: &str) -> String {
    if eol == "\n" {
        text.to_owned()
    } else {
        text.replace("\r\n", "\n").replace('\n', eol)
    }
}

/// The text that replaces the matched window: the model's own, with its
/// terminators moved onto the file's and its indentation moved onto the file's
/// (FR-TOOL-EDIT-3).
///
/// The move is one prefix for the whole block: whatever the replacement indents
/// a line with that the block also indented its first line with becomes what the
/// file indents that line with, so nested levels keep their depth while the
/// style becomes the file's — a block written in four-space steps lands in a
/// tab-indented file as tabs. A line whose indentation does not begin with the
/// block's is left exactly as the model wrote it: the executor translates the
/// indentation the block lets it translate, and invents nothing.
pub(super) fn reindent(
    content: &str,
    source: &[(usize, String)],
    window: &Candidate,
    search: &str,
    replacement: &str,
) -> String {
    let eol = eol_at(content, line_offset(content, window.first));
    let replacement = normalize_newlines(replacement, eol);
    match indentation_pair(content, source, window, search) {
        Some((from, to)) if from != to => reindent_text(&replacement, from, to),
        _ => replacement,
    }
}

/// The indentation the block starts at and the one the file gave the same line:
/// what the replacement's indentation is moved between. `None` when the window
/// cannot be lined up with the block at all, which is a file with fewer lines
/// than the block and nothing to move anything onto.
pub(super) fn indentation_pair<'a>(
    content: &'a str,
    source: &[(usize, String)],
    window: &Candidate,
    search: &'a str,
) -> Option<(&'a str, &'a str)> {
    let lines = line_texts(content);
    let first = *lines.get(source.get(window.start)?.0)?;
    let block = search
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    Some((indentation(block), indentation(first)))
}

/// Moves every line of `text` from one indentation onto another.
pub(super) fn reindent_text(text: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(8));
    for piece in text.split_inclusive('\n') {
        let (body, terminator) = split_terminator(piece);
        if body.trim_start().is_empty() {
            out.push_str(body);
        } else {
            out.push_str(&map_indent(indentation(body), from, to));
            out.push_str(body.trim_start());
        }
        out.push_str(terminator);
    }
    out
}

/// Moves one indentation onto another: every `from` the indentation starts with
/// becomes a `to`, so a line nested three levels deep moves by three. An empty
/// `from` — a block written flush left — moves as a whole.
pub(super) fn map_indent(indent: &str, from: &str, to: &str) -> String {
    let mut mapped = String::with_capacity(indent.len().saturating_add(to.len()));
    let mut rest = indent;
    if from.is_empty() {
        mapped.push_str(to);
    } else {
        while let Some(after) = rest.strip_prefix(from) {
            mapped.push_str(to);
            rest = after;
        }
    }
    mapped.push_str(rest);
    mapped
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

/// The byte offset a line starts at.
pub(super) fn line_offset(content: &str, line: usize) -> usize {
    line_starts(content)
        .get(line)
        .copied()
        .unwrap_or(content.len())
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
