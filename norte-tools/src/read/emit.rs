//! Content classification and projection of the selected rows.

use super::selection::selects;
use super::{
    Error, MAX_GROUPS, REGEX_DFA_LIMIT, REGEX_SIZE_LIMIT, ReadLine, ReadRequest, Regex,
    RegexBuilder, Result, Row, TextKind, char_window, clip, escape,
};

/// Projects each row once and does not construct rows after the caller stops.
pub(super) fn project_rows<'a>(
    text: &'a str,
    rows: &'a [Row],
    pattern: Option<&'a Regex>,
    request: &'a ReadRequest,
    width: usize,
) -> impl Iterator<Item = ReadLine> + 'a {
    let mut sources = text.lines().enumerate();
    rows.iter().map_while(move |row| {
        let (_, source) = sources.find(|(index, _)| *index == row.index)?;
        // The marker follows the pattern, even when context exposes a match
        // outside the requested match cap.
        let selected =
            row.matched || pattern.is_some_and(|pattern| selects(pattern, source, request));
        let (display, clipped) = match (selected, pattern) {
            (true, Some(pattern)) => clip_around(source, pattern, width),
            _ => clip(source, width),
        };
        let (groups, column) = match (selected, pattern) {
            (true, Some(pattern)) => capture(pattern, source, width),
            _ => (Vec::new(), None),
        };
        Some(ReadLine {
            number: row.index.saturating_add(1),
            text: escape(&display),
            matched: selected,
            groups,
            column,
            truncated: clipped,
        })
    })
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
