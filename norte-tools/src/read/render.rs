//! Builds the rendered text and structured view of one read page.

use std::fmt::{self, Write as _};

use norte_core::{Error, Part};

use super::{NUMBER_WIDTH, ReadLimits, ReadLine, ReadOutput, Result, TextKind, ToolOutput, escape};

pub(super) fn render(
    mut output: ReadOutput,
    lines: impl Iterator<Item = ReadLine>,
    next: Option<usize>,
    limits: &ReadLimits,
    can_resume: impl FnMut(usize) -> bool,
) -> Result<ToolOutput> {
    let mut text = PageText {
        text: String::new(),
        limit: limits.max_output_bytes,
        max_lines: limits.max_lines.max(1),
    };
    let written = write_page(&mut text, &mut output, lines, next, can_resume);
    if written.is_err() {
        output.truncated = output.selected > 0 && !output.count_only;
    }
    audit(&output);
    written?;
    Ok(ToolOutput {
        parts: vec![Part::text(text.text)],
        structured: Some(serde_json::to_value(&output)?),
        is_error: output.text_kind == TextKind::Binary,
    })
}

fn write_page(
    text: &mut PageText,
    output: &mut ReadOutput,
    lines: impl Iterator<Item = ReadLine>,
    next: Option<usize>,
    can_resume: impl FnMut(usize) -> bool,
) -> Result<()> {
    prelude(text, output).map_err(|_| text.byte_limit())?;
    if output.text_kind != TextKind::Binary && !output.count_only && output.selected > 0 {
        page(text, output, lines, next, can_resume)?;
    }
    Ok(())
}

struct PageText {
    text: String,
    limit: usize,
    max_lines: usize,
}

impl PageText {
    fn byte_limit(&self) -> Error {
        Error::LimitExceeded {
            what: "rendered read bytes".to_owned(),
            limit: self.limit,
        }
    }

    fn line_limit(&self) -> Error {
        Error::LimitExceeded {
            what: "read page lines".to_owned(),
            limit: self.max_lines,
        }
    }
}

impl fmt::Write for PageText {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        if value.len() > self.limit.saturating_sub(self.text.len()) {
            return Err(fmt::Error);
        }
        self.text.push_str(value);
        Ok(())
    }
}

struct PageEnd {
    bytes: usize,
    shown: usize,
    next: usize,
}

impl PageEnd {
    fn fit(text: &mut PageText, output: &ReadOutput, next: usize) -> Option<Self> {
        let shown = output.lines.len();
        if shown == 0 {
            return None;
        }
        let bytes = text.text.len();
        let fits = footer(text, shown, output.selected, next).is_ok();
        text.text.truncate(bytes);
        fits.then_some(Self { bytes, shown, next })
    }

    fn finish(self, text: &mut PageText, output: &mut ReadOutput) -> Result<()> {
        text.text.truncate(self.bytes);
        output.lines.truncate(self.shown);
        output.shown = self.shown;
        output.truncated = true;
        output.next_start = Some(self.next);
        footer(text, self.shown, output.selected, self.next).map_err(|_| text.byte_limit())
    }
}

fn page(
    text: &mut PageText,
    output: &mut ReadOutput,
    lines: impl Iterator<Item = ReadLine>,
    next: Option<usize>,
    mut can_resume: impl FnMut(usize) -> bool,
) -> Result<()> {
    let mut end = None;
    for line in lines {
        // Test the actual footer at this boundary, not an estimated reserve.
        // A complete page can fit even when this prefix plus a footer cannot.
        end = PageEnd::fit(text, output, line.number)
            .filter(|end| can_resume(end.next))
            .or(end);
        if row(text, output.lines.last(), &line).is_err() {
            return end.ok_or_else(|| text.byte_limit())?.finish(text, output);
        }
        output.lines.push(line);
    }
    if let Some(next) = next {
        let resumable = can_resume(next);
        if resumable {
            end = PageEnd::fit(text, output, next).or(end);
        }
        let end = end.ok_or_else(|| {
            if !resumable && output.lines.len() == text.max_lines {
                text.line_limit()
            } else {
                text.byte_limit()
            }
        })?;
        return end.finish(text, output);
    }
    output.shown = output.lines.len();
    Ok(())
}

fn prelude(text: &mut PageText, output: &ReadOutput) -> fmt::Result {
    // Escaping cannot shorten a path. Reject an oversized one before allocating its display.
    if output.path.as_os_str().len() > text.limit {
        return Err(fmt::Error);
    }
    write!(
        text,
        "read {} ({}, {} line(s), {} bytes)",
        escape(&output.path.to_string_lossy()),
        kind_text(output.text_kind),
        output.total_lines,
        output.bytes
    )?;
    if output.text_kind == TextKind::Binary {
        return writeln!(text, ": binary content is not shown");
    }
    writeln!(text)?;
    if output.text_kind == TextKind::Lossy {
        writeln!(
            text,
            "note: not valid UTF-8; bytes that are not text are shown as U+FFFD"
        )?;
    }
    if output.count_only {
        return writeln!(
            text,
            "{} of {} line(s) selected",
            output.selected, output.total_lines
        );
    }
    if output.total_lines == 0 {
        writeln!(text, "the file is empty")?;
    } else if output.selected == 0 {
        writeln!(
            text,
            "no line was selected: the file has {} line(s); check lines.start and the pattern",
            output.total_lines
        )?;
    }
    Ok(())
}

fn row(text: &mut PageText, previous: Option<&ReadLine>, line: &ReadLine) -> fmt::Result {
    if previous.is_some_and(|prior| line.number > prior.number.saturating_add(1)) {
        writeln!(text, "--")?;
    }
    let marker = if line.matched { ':' } else { '-' };
    writeln!(text, "{:>NUMBER_WIDTH$}{marker} {}", line.number, line.text)?;
    if line.groups.iter().any(Option::is_some) {
        write!(text, "       groups:")?;
        for (index, group) in line.groups.iter().enumerate() {
            write!(text, " {}=", index.saturating_add(1))?;
            match group {
                Some(value) => text.write_str(&escape(value))?,
                None => text.write_str("-")?,
            }
        }
        writeln!(text)?;
    }
    Ok(())
}

fn footer(text: &mut PageText, shown: usize, selected: usize, next: usize) -> fmt::Result {
    writeln!(
        text,
        "... cut short after {shown} line(s) of {selected} selected; continue with lines.start = {next}"
    )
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
