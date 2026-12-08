//! One region of the file as a failure shows it.

use super::super::types::Snippet;
use crate::text::{clip, escape};

/// Width of one reported line.
const MAX_LINE_WIDTH: usize = 200;
/// Lines shown of one reported region.
const MAX_SNIPPET_LINES: usize = 40;

/// The lines around `first..=last`, with the line numbers the file has now,
/// clipped so one long line cannot push the rest out of the report.
pub(crate) fn snippet(lines: &[&str], first: usize, last: usize, context: usize) -> Snippet {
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
pub(crate) fn shown_line(line: &str) -> String {
    let (text, _) = clip(line, MAX_LINE_WIDTH);
    escape(&text).replace('\t', "\\t")
}
