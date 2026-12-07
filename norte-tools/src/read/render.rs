//! The result rendering of a read: the model text, the groups and the audit trail.

use super::{NUMBER_WIDTH, Part, ReadOutput, Result, TextKind, ToolOutput};

pub(super) fn render(output: &ReadOutput) -> Result<ToolOutput> {
    audit(output);
    Ok(ToolOutput {
        parts: vec![Part::text(describe(output))],
        structured: Some(serde_json::to_value(output)?),
        is_error: output.text_kind == TextKind::Binary,
    })
}

pub(super) fn describe(output: &ReadOutput) -> String {
    use std::fmt::Write as _;

    let mut text = format!(
        "read {} ({}, {} line(s), {} bytes)",
        output.path.display(),
        kind_text(output.text_kind),
        output.total_lines,
        output.bytes
    );
    if output.text_kind == TextKind::Binary {
        let _ = writeln!(text, ": binary content is not shown");
        return text;
    }
    let _ = writeln!(text);
    if output.text_kind == TextKind::Lossy {
        let _ = writeln!(
            text,
            "note: not valid UTF-8; bytes that are not text are shown as U+FFFD"
        );
    }
    if output.count_only {
        let _ = writeln!(
            text,
            "{} of {} line(s) selected",
            output.selected, output.total_lines
        );
        return text;
    }
    if output.lines.is_empty() {
        if output.total_lines == 0 {
            let _ = writeln!(text, "the file is empty");
        } else {
            let _ = writeln!(
                text,
                "no line was selected: the file has {} line(s); check lines.start and the pattern",
                output.total_lines
            );
        }
        return text;
    }

    for (position, line) in output.lines.iter().enumerate() {
        if let Some(previous) = position.checked_sub(1).and_then(|at| output.lines.get(at)) {
            if line.number > previous.number.saturating_add(1) {
                let _ = writeln!(text, "--");
            }
        }
        let marker = if line.matched { ':' } else { '-' };
        let _ = writeln!(
            text,
            "{:>width$}{marker} {}",
            line.number,
            line.text,
            width = NUMBER_WIDTH
        );
        if let Some(groups) = render_groups(&line.groups) {
            let _ = writeln!(text, "       groups: {groups}");
        }
    }
    if let Some(next) = output.next_start {
        let _ = writeln!(
            text,
            "... cut short after {} line(s) of {} selected; continue with lines.start = {next}",
            output.shown, output.selected
        );
    }
    text
}

/// The captured groups of a matched line, when the pattern had any.
fn render_groups(groups: &[Option<String>]) -> Option<String> {
    if groups.is_empty() || groups.iter().all(Option::is_none) {
        return None;
    }
    let rendered: Vec<String> = groups
        .iter()
        .enumerate()
        .map(|(index, group)| match group {
            Some(value) => format!("{}={value}", index.saturating_add(1)),
            None => format!("{}=-", index.saturating_add(1)),
        })
        .collect();
    Some(rendered.join(" "))
}

fn kind_text(kind: TextKind) -> &'static str {
    match kind {
        TextKind::Utf8 => "utf8",
        TextKind::Lossy => "lossy",
        TextKind::Binary => "binary",
    }
}

fn audit(output: &ReadOutput) {
    tracing::info!(
        target: "norte.audit",
        tool = "read",
        path = %output.path.display(),
        text_kind = ?output.text_kind,
        bytes = output.bytes,
        total_lines = output.total_lines,
        selected = output.selected,
        shown = output.shown,
        truncated = output.truncated,
        content_digest = %output.content_digest,
        request_digest = %output.request_digest,
        "file read"
    );
}
