//! The text and structure a call returns.

use super::super::matching::MAX_OCCURRENCES;
use super::super::types::{
    EditCode, EditFailure, EditFailureReason, EditMatch, EditOutcome, MatchKind,
};
use super::audit::audit;
use norte_core::{Part, Result, ToolOutput};

pub(crate) fn render(outcome: &EditOutcome, hints: &[(usize, String)]) -> Result<ToolOutput> {
    audit(outcome);
    Ok(ToolOutput {
        parts: vec![Part::text(describe(outcome, hints))],
        structured: Some(serde_json::to_value(outcome)?),
        is_error: outcome.code != EditCode::Applied,
    })
}

/// The report: what was done, what was not, and why, one line per edit.
pub(crate) fn describe(outcome: &EditOutcome, hints: &[(usize, String)]) -> String {
    use std::fmt::Write as _;

    let mut text = String::new();
    let edits = outcome.matches.len().saturating_add(outcome.failures.len());
    match outcome.code {
        EditCode::Applied => return applied(outcome),
        EditCode::Partial if outcome.written => {
            let _ = writeln!(
                text,
                "edited {}: {} of {edits} edit(s) applied and were written; the rest did not",
                outcome.path.display(),
                outcome.matches.len()
            );
        }
        EditCode::Partial => {
            let _ = writeln!(
                text,
                "edit failed: nothing was written to {}; {} of {edits} edit(s) applied in memory, but the final text was unchanged",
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
pub(crate) fn describe_failure(text: &mut String, failure: &EditFailure) {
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
pub(crate) fn applied(outcome: &EditOutcome) -> String {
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
pub(crate) fn ambiguous_report(failure: &EditFailure) -> String {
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
pub(crate) fn out_of_range(failure: &EditFailure) -> String {
    format!(
        "edit {} asks for occurrence {} but the block matches {} time(s); the number counts from \
         1 in file order",
        failure.edit,
        failure.asked_occurrence.unwrap_or(0),
        failure.occurrences
    )
}

pub(crate) fn match_text(entry: &EditMatch) -> String {
    match entry.kind {
        MatchKind::Exact => "exact".to_owned(),
        MatchKind::Whitespace => "whitespace".to_owned(),
        MatchKind::Fuzzy => format!("fuzzy {:.0}%", entry.confidence * 100.0),
    }
}

pub(crate) fn closeness(failure: &EditFailure) -> String {
    failure.confidence.map_or_else(String::new, |confidence| {
        format!(
            "; the closest region is {:.0}% similar",
            confidence.clamp(0.0, 1.0) * 100.0
        )
    })
}
