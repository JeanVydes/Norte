//! The report an edit returns: what applied, what failed and why.

use super::{
    EditCode, EditFailure, EditFailureReason, EditMatch, EditOutcome, MAX_LINE_WIDTH,
    MAX_OCCURRENCES, MAX_SNIPPET_LINES, MatchKind, Part, Result, Snippet, ToolOutput, clip, escape,
};

/// The lines around `first..=last`, with the line numbers the file has now,
/// clipped so one long line cannot push the rest out of the report.
pub(super) fn snippet(lines: &[&str], first: usize, last: usize, context: usize) -> Snippet {
    let start = first.saturating_sub(context);
    let end = last
        .saturating_add(context)
        .min(lines.len().saturating_sub(1));
    let shown: &[&str] = lines.get(start..=end).unwrap_or_default();
    let kept = shown.len().min(MAX_SNIPPET_LINES);
    Snippet {
        start_line: start.saturating_add(1),
        lines: shown
            .iter()
            .take(kept)
            .map(|line| shown_line(line))
            .collect(),
        skipped: shown.len().saturating_sub(kept),
    }
}

/// One line as a failure shows it: clipped to a readable width, with a trailing
/// `…` where the width cut it, and with the characters a terminal would act on
/// escaped, so a line in the file cannot hide or reorder the rest of the report
/// (FR-TOOL-EDIT-4).
pub(super) fn shown_line(line: &str) -> String {
    let (text, _) = clip(line, MAX_LINE_WIDTH);
    escape(&text).replace('\t', "\\t")
}

pub(super) fn render(outcome: &EditOutcome, hints: &[(usize, String)]) -> Result<ToolOutput> {
    audit(outcome);
    Ok(ToolOutput {
        parts: vec![Part::text(describe(outcome, hints))],
        structured: Some(serde_json::to_value(outcome)?),
        is_error: outcome.code != EditCode::Applied,
    })
}

/// The report: what was done, what was not, and why, one line per edit.
pub(super) fn describe(outcome: &EditOutcome, hints: &[(usize, String)]) -> String {
    use std::fmt::Write as _;

    let mut text = String::new();
    let edits = outcome.matches.len().saturating_add(outcome.failures.len());
    match outcome.code {
        EditCode::Applied => return applied(outcome),
        EditCode::Partial => {
            let _ = writeln!(
                text,
                "edited {}: {} of {edits} edit(s) applied and were written; the rest did not",
                outcome.path.display(),
                outcome.matches.len()
            );
        }
        EditCode::Unchanged => {
            let _ = writeln!(
                text,
                "edit failed: nothing was written to {}; the {} edit(s) each matched, but \
                 together they leave the file exactly as it was, so the change you meant is \
                 not in any new",
                outcome.path.display(),
                outcome.matches.len()
            );
        }
        _ => {
            let _ = writeln!(
                text,
                "edit failed: nothing was written to {}",
                outcome.path.display()
            );
        }
    }
    let Some(failure) = outcome.failures.first() else {
        return text;
    };
    if outcome.matches.is_empty() {
        let _ = writeln!(text, "the lines below are the file as it is");
    }
    let _ = failure;
    for failure in &outcome.failures {
        describe_failure(&mut text, failure);
        if let Some((_, hint)) = hints.iter().find(|(edit, _)| *edit == failure.edit) {
            let _ = writeln!(text, "{hint}");
        }
        // Two candidates of an ambiguous block can render identically — two lines
        // apart are alike in every neighbourhood a report can show — so the heading
        // numbers them the way `occurrence` counts. Without the number the two
        // snippets are a puzzle; with it, the answer to "which one?" is one digit.
        let numbered = failure.reason == EditFailureReason::Ambiguous
            && failure.confidence.is_none()
            && failure.candidates.len() > 1;
        for (index, candidate) in failure.candidates.iter().enumerate() {
            let last = candidate
                .start_line
                .saturating_add(candidate.lines.len().saturating_sub(1));
            if numbered {
                let _ = writeln!(
                    text,
                    "occurrence {} at lines {}-{last}:",
                    index.saturating_add(1),
                    candidate.start_line
                );
            } else {
                let _ = writeln!(text, "lines {}-{last}:", candidate.start_line);
            }
            for (offset, line) in candidate.lines.iter().enumerate() {
                let _ = writeln!(
                    text,
                    "{:>5} | {line}",
                    candidate.start_line.saturating_add(offset)
                );
            }
            if candidate.skipped > 0 {
                let _ = writeln!(text, "        … {} more line(s)", candidate.skipped);
            }
        }
    }
    text
}

/// One failed edit's reason, in the model's words.
pub(super) fn describe_failure(text: &mut String, failure: &EditFailure) {
    use std::fmt::Write as _;

    match failure.reason {
        EditFailureReason::Ambiguous => {
            let _ = writeln!(text, "{}", ambiguous_report(failure));
        }
        EditFailureReason::NoSuchOccurrence => {
            let _ = writeln!(text, "{}", out_of_range(failure));
        }
        EditFailureReason::NoMatch => {
            let _ = writeln!(
                text,
                "edit {} has no exact match for its {} line(s){}; retry using the displayed file text. Tabs in the snippets are written as `\\t`; spaces are literal.",
                failure.edit,
                failure.search_lines,
                closeness(failure)
            );
        }
        EditFailureReason::Unchanged => {
            let _ = writeln!(
                text,
                "edit {} matched, but its new text is exactly what the file already has there, so \
                 it would change nothing; put the new text in new",
                failure.edit
            );
        }
    }
}
pub(super) fn applied(outcome: &EditOutcome) -> String {
    use std::fmt::Write as _;

    let mut text = String::new();
    let _ = writeln!(
        text,
        "edited {}: {} edit(s) applied ({} lines, {} bytes)",
        outcome.path.display(),
        outcome.matches.len(),
        outcome.total_lines,
        outcome.bytes
    );
    for entry in &outcome.matches {
        let _ = writeln!(
            text,
            "  edit {}: {} at lines {}-{}",
            entry.edit,
            match_text(entry),
            entry.start_line,
            entry.end_line
        );
    }
    text
}

/// The report for a block that matched in more than one place.
///
/// The advice used to be to widen the block, and only that. It is the wrong
/// first answer for the case this hits most: two identical lines a file apart
/// cannot be told apart by any amount of surrounding context, and copying twenty
/// lines to disambiguate something the file already numbers is work the request
/// does not have to do. Naming the occurrence is one number.
pub(super) fn ambiguous_report(failure: &EditFailure) -> String {
    if failure.confidence.is_some() {
        return format!(
            "edit {} has {} plausible region(s) and no single one is clearly best; widen the \
             block until one is",
            failure.edit, failure.occurrences
        );
    }
    let at_least = if failure.occurrences > MAX_OCCURRENCES {
        "at least "
    } else {
        ""
    };
    format!(
        "edit {} matches {at_least}{} time(s), so it does not say which one to change; set \
         \"occurrence\" to pick one (1 is the first, in file order), or widen the block until \
         only one place matches",
        failure.edit, failure.occurrences
    )
}

/// The report for an `occurrence` the file does not have.
pub(super) fn out_of_range(failure: &EditFailure) -> String {
    format!(
        "edit {} asks for occurrence {} but the block matches {} time(s); the number counts from \
         1 in file order",
        failure.edit,
        failure.asked_occurrence.unwrap_or(0),
        failure.occurrences
    )
}

pub(super) fn match_text(entry: &EditMatch) -> String {
    match entry.kind {
        MatchKind::Exact => "exact".to_owned(),
        MatchKind::Whitespace => "whitespace".to_owned(),
        MatchKind::Fuzzy => format!("fuzzy {:.0}%", entry.confidence * 100.0),
    }
}

pub(super) fn closeness(failure: &EditFailure) -> String {
    failure.confidence.map_or_else(String::new, |confidence| {
        format!(
            "; the closest region is {:.0}% similar",
            confidence.clamp(0.0, 1.0) * 100.0
        )
    })
}

/// A retry hint for the most common escaping mistake: a JSON string that was
/// meant to contain a line break but arrived as the two characters `\n` (or the
/// reverse), so a block that looks identical in a chat window does not exist in
/// the file. The hint is text only; matching stays literal and unchanged.
pub(super) fn escape_hint(search: &str, content: &str) -> Option<String> {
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
pub(super) fn literal_escape(text: &str) -> Option<&'static str> {
    ["\\n", "\\r", "\\t"]
        .into_iter()
        .find(|needle| text.contains(*needle))
}

/// The first real line break or tab in a block, if the block has one.
pub(super) fn real_break(text: &str) -> Option<&'static str> {
    [('\n', "\\n"), ('\r', "\\r"), ('\t', "\\t")]
        .into_iter()
        .find_map(|(needle, label)| text.contains(needle).then_some(label))
}

/// Turns the two-character escapes a JSON caller may have meant into the real
/// characters. A backslash before anything else is left exactly as written, so
/// a Windows path is not mistaken for an escape sequence.
pub(super) fn unescape_breaks(text: &str) -> String {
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

pub(super) fn escape_breaks(text: &str) -> String {
    text.replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

/// Whether `content` has `needle`, treating a CRLF file as also having the LF
/// form so a hint is not lost to a line-ending difference.
pub(super) fn contains_text(content: &str, needle: &str) -> bool {
    content.contains(needle)
        || (content.contains('\r') && content.replace("\r\n", "\n").contains(needle))
}

/// Records what an edit did where a trail can find it: the versions it worked
/// from and left, and — since a fallback is the one thing here the model did not
/// ask for — how many edits landed without an exact match and how close the
/// loosest of them was.
pub(super) fn audit(outcome: &EditOutcome) {
    let approximate = outcome
        .matches
        .iter()
        .filter(|entry| entry.kind != MatchKind::Exact)
        .count();
    let loose = outcome
        .matches
        .iter()
        .map(|entry| entry.confidence)
        .reduce(f64::min);
    tracing::info!(
        target: "norte.audit",
        tool = "edit",
        code = ?outcome.code,
        path = %outcome.path.display(),
        written = outcome.written,
        applied = outcome.matches.len(),
        approximate,
        loose_confidence = loose,
        before_digest = %outcome.before_digest,
        content_digest = %outcome.content_digest,
        request_digest = %outcome.request_digest,
        "file edited"
    );
}
