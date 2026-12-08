//! Retry hints for the escaping mistakes a model makes.

/// A retry hint for the most common escaping mistake: a JSON string that was
/// meant to contain a line break but arrived as the two characters `\n` (or the
/// reverse), so a block that looks identical in a chat window does not exist in
/// the file. The hint is text only; matching stays literal and unchanged.
pub(crate) fn escape_hint(search: &str, content: &str) -> Option<String> {
    if let Some(literal) = literal_escape(search) {
        let unescaped = unescape_breaks(search);
        if contains_text(content, &unescaped) {
            return Some(format!(
                "hint: the search contains the two characters `{literal}`, but the file has the \
                 real character there; send it directly. The search is literal text, not a regex."
            ));
        }
    }
    if let Some(real) = real_break(search) {
        let escaped = escape_breaks(search);
        if contains_text(content, &escaped) {
            return Some(format!(
                "hint: the file contains the two characters `{real}` on one line, not the real \
                 character; if you meant that text, send a backslash followed by the letter."
            ));
        }
    }
    None
}

/// The first escaped line break or tab in a block, if the block has one.
pub(crate) fn literal_escape(text: &str) -> Option<&'static str> {
    ["\\n", "\\r", "\\t"]
        .into_iter()
        .find(|needle| text.contains(*needle))
}

/// The first real line break or tab in a block, if the block has one.
pub(crate) fn real_break(text: &str) -> Option<&'static str> {
    [('\n', "\\n"), ('\r', "\\r"), ('\t', "\\t")]
        .into_iter()
        .find_map(|(needle, label)| text.contains(needle).then_some(label))
}

/// Turns the two-character escapes a JSON caller may have meant into the real
/// characters. A backslash before anything else is left exactly as written, so
/// a Windows path is not mistaken for an escape sequence.
pub(crate) fn unescape_breaks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

pub(crate) fn escape_breaks(text: &str) -> String {
    text.replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

/// Whether `content` has `needle`, treating a CRLF file as also having the LF
/// form so a hint is not lost to a line-ending difference.
pub(crate) fn contains_text(content: &str, needle: &str) -> bool {
    content.contains(needle)
        || (content.contains('\r') && content.replace("\r\n", "\n").contains(needle))
}
