//! Turning selected lines into the result: classification, pattern capture and cost.

use super::{
    Emitted, Error, GROUP_OVERHEAD, LINE_OVERHEAD, MARKER_OVERHEAD, MAX_GROUPS, REGEX_DFA_LIMIT,
    REGEX_SIZE_LIMIT, ReadLimits, ReadLine, Regex, RegexBuilder, Result, Row, TextKind,
    char_window, clip, escape, lines_between,
};

/// Renders the rows under the output caps, so one result stays readable whatever
/// the file holds. The first line is always rendered, which is what makes
/// [`crate::read::ReadOutput::next_start`] a step forward rather than a loop
/// (FR-TOOL-READ-4).
pub(super) fn emit(
    text: &str,
    rows: &[Row],
    pattern: Option<&Regex>,
    invert: bool,
    limits: &ReadLimits,
) -> Emitted {
    let max_lines = limits.max_lines.max(1);
    let max_line_width = limits.max_line_width.max(1);
    let mut lines = Vec::new();
    let mut bytes = 0usize;
    let mut truncated = false;
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Emitted { lines, truncated };
    };
    let mut at = 0usize;
    for (index, source) in lines_between(text, first.index, last.index) {
        let Some(row) = rows.get(at) else {
            break;
        };
        if row.index != index {
            continue;
        }
        at = at.saturating_add(1);
        if lines.len() >= max_lines {
            truncated = true;
            break;
        }
        // A line the pattern selects is marked as selected even when it sits in
        // the context of an earlier one and fell past the match cap: the marker
        // has to answer "did the request select this line", not "did the cap
        // keep it".
        let selected =
            row.matched || pattern.is_some_and(|pattern| pattern.is_match(source) != invert);
        let (display, clipped) = match (selected, pattern) {
            (true, Some(pattern)) => clip_around(source, pattern, max_line_width),
            _ => clip(source, max_line_width),
        };
        let display = escape(&display);
        let (groups, column) = match (selected, pattern) {
            (true, Some(pattern)) => capture(pattern, source, max_line_width),
            _ => (Vec::new(), None),
        };
        let cost = line_cost(row.index.saturating_add(1), &display, &groups);
        if !lines.is_empty() && bytes.saturating_add(cost) > limits.max_output_bytes {
            truncated = true;
            break;
        }
        bytes = bytes.saturating_add(cost);
        lines.push(ReadLine {
            number: row.index.saturating_add(1),
            text: display,
            matched: selected,
            groups,
            column,
            truncated: clipped,
        });
    }
    Emitted { lines, truncated }
}

/// What kind of content the bytes are. Only the bytes are trusted: a NUL byte
/// or a byte-order mark for another encoding makes the content binary whatever
/// else it looks like — a zero-filled file and a UTF-16 text are both valid
/// UTF-8 and neither is text to show — and only then does UTF-8 decide between
/// text and text with replacement characters (FR-TOOL-READ-2).
pub(super) fn classify(bytes: &[u8]) -> TextKind {
    if bytes.contains(&0) || opens_with_a_foreign_bom(bytes) {
        return TextKind::Binary;
    }
    if std::str::from_utf8(bytes).is_ok() {
        return TextKind::Utf8;
    }
    TextKind::Lossy
}

/// Whether the content opens with a UTF-16 byte-order mark. UTF-16 of anything
/// outside ASCII holds no NUL byte, so the mark is what gives it away.
pub(super) fn opens_with_a_foreign_bom(bytes: &[u8]) -> bool {
    matches!(bytes, [0xff, 0xfe, ..] | [0xfe, 0xff, ..])
}

pub(super) fn compile(pattern: &str, ignore_case: bool) -> Result<Regex> {
    let regex = RegexBuilder::new(pattern)
        .case_insensitive(ignore_case)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_DFA_LIMIT)
        .build()
        .map_err(|error| {
            Error::InvalidInput(format!("read: invalid pattern `{pattern}`: {error}"))
        })?;
    let groups = regex.captures_len().saturating_sub(1);
    if groups > MAX_GROUPS {
        return Err(Error::InvalidInput(format!(
            "read: the pattern declares {groups} capture groups, and at most {MAX_GROUPS} are shown"
        )));
    }
    Ok(regex)
}

/// The number of bytes a rendered line costs, its text aside: the number column,
/// the marker and the space after it, and every capture group with the index
/// that names it. All of it lands in the result, so all of it is paid for
/// (FR-TOOL-READ-4).
pub(super) fn line_cost(number: usize, text: &str, groups: &[Option<String>]) -> usize {
    let column = decimals(number)
        .saturating_add(MARKER_OVERHEAD)
        .max(LINE_OVERHEAD);
    let captured: usize = groups
        .iter()
        .flatten()
        .map(|group| group.len().saturating_add(GROUP_OVERHEAD))
        .fold(0, usize::saturating_add);
    column.saturating_add(text.len()).saturating_add(captured)
}

/// How many characters a number takes. The byte budget was written for a
/// five-digit column; a longer file costs more and has to pay for it.
pub(super) fn decimals(mut number: usize) -> usize {
    let mut digits = 1usize;
    while number >= 10 {
        number /= 10;
        digits = digits.saturating_add(1);
    }
    digits
}

/// The capture groups of the first match on a line, from group 1 on, and the
/// column it starts at. A group is clipped like the line it came from, so no
/// pattern can put more text into a result than the line could (FR-TOOL-READ-4).
pub(super) fn capture(
    pattern: &Regex,
    line: &str,
    width: usize,
) -> (Vec<Option<String>>, Option<usize>) {
    let Some(captures) = pattern.captures(line) else {
        return (Vec::new(), None);
    };
    let column = captures.get(0).map_or(1, |whole| {
        line[..whole.start()].chars().count().saturating_add(1)
    });
    let groups = captures
        .iter()
        .skip(1)
        .map(|group| group.map(|found| clip(found.as_str(), width).0))
        .collect();
    (groups, Some(column))
}

/// Clips a line around its match rather than at its start: the match is why the
/// line was selected, so the text shown has to contain it, while the column the
/// result reports stays the character position in the whole line
/// (FR-TOOL-READ-5).
pub(super) fn clip_around(line: &str, pattern: &Regex, width: usize) -> (String, bool) {
    if line.chars().count() <= width {
        return (line.to_owned(), false);
    }
    let Some(found) = pattern.find(line) else {
        return clip(line, width);
    };
    // Two characters are held back for the elision markers, so the result stays
    // inside `width` whatever it has to show.
    let body = width.saturating_sub(2).max(1);
    let start = line[..found.start()].chars().count();
    let end = line[..found.end()].chars().count();
    let matched = end.saturating_sub(start).min(body);
    let begin = start.saturating_sub(body.saturating_sub(matched) / 2);
    let (window, trailing) = char_window(line, begin, body);
    let mut shown = String::with_capacity(window.len().saturating_add(8));
    if begin > 0 {
        shown.push('…');
    }
    shown.push_str(&window);
    if trailing {
        shown.push('…');
    }
    (shown, true)
}
