//! The read executor: bounded, selectable reads of a text file
//! (FR-TOOL-READ-1 .. FR-TOOL-READ-5).
//!
//! A read is a projection of a file, not the file. The request says which lines
//! matter — a range, the tail, or the lines a pattern selects with context
//! around them — and the result says what it showed and where to continue, so a
//! file larger than one tool result is paged rather than refused. Nothing is
//! taken on trust from metadata: the bytes are read under a hard cap and
//! classified, so a file that grows between a check and the read cannot slip
//! past it, and a binary file is reported instead of being sprayed into the
//! model's context.

use std::path::PathBuf;
use std::sync::Arc;

use norte_core::{
    Digest, Error, FnExecutor, Part, Result, ToolDeclaration, ToolMetadata, ToolOutput,
};
use regex::{Regex, RegexBuilder};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::files::{FileSystem, LocalFileSystem};
use crate::text::{char_window, clip, escape};

mod emit;
mod render;
mod selection;
mod types;

use emit::{classify, compile, emit};
use selection::{count_lines, lines_between, select};
pub use types::*;

/// Columns a line number takes in the rendered result.
const NUMBER_WIDTH: usize = 5;
/// Bytes a rendered line costs beyond its text and its number: the marker
/// between them and the newline.
const MARKER_OVERHEAD: usize = 3;
/// Bytes a rendered line costs on top of its text: the number, the separator
/// and the newline.
const LINE_OVERHEAD: usize = NUMBER_WIDTH + MARKER_OVERHEAD;
/// Capture groups kept from one pattern. A model-written pattern can declare
/// hundreds and each one is a string in the result, so a pattern that declares
/// more is refused before it can be run (FR-TOOL-READ-4).
const MAX_GROUPS: usize = 16;
/// Longest pattern accepted, before the regex engine sees it.
const MAX_PATTERN_BYTES: usize = 4096;
/// Cap on the compiled program of one pattern, and on its lazy DFA. The
/// engine's defaults (10 MB and 2 MB) are sized for an application's own
/// patterns, not for a pattern a model wrote this turn.
const REGEX_SIZE_LIMIT: usize = 1024 * 1024;
const REGEX_DFA_LIMIT: usize = 256 * 1024;
/// Bytes a capture group costs in a result beyond its text: the index that
/// names it and the separators around it.
const GROUP_OVERHEAD: usize = 4;

/// Reads a text file, whole or selected (FR-TOOL-READ-1).
///
/// The path comes from the request: what may be read is the host's policy
/// (FR-POL-1), not the executor's business.
#[norte_core::tool(
    name = "read",
    description = "Read a text file. On its own it reads from the first line; set lines to a range, tail to the last lines, or pattern to the lines a regular expression selects with context around them. The result reports how many lines the file has, whether it was cut short and the line to continue at, so a file within the host's size limit is paged rather than lost. A binary file fails the call instead of being shown."
)]
pub struct ReadTool {
    limits: ReadLimits,
    files: Arc<dyn FileSystem>,
}

impl ReadTool {
    /// A read tool with the default limits.
    #[must_use]
    pub fn new() -> Self {
        Self {
            limits: ReadLimits::default(),
            files: Arc::new(LocalFileSystem),
        }
    }

    /// Sets where the files live.
    ///
    /// The default is [`LocalFileSystem`], the files of this host.
    #[must_use]
    pub fn with_file_system(mut self, files: Arc<dyn FileSystem>) -> Self {
        self.files = files;
        self
    }

    /// Sets the bounds on what may be read.
    #[must_use]
    pub fn with_limits(mut self, limits: ReadLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Turns the tool into a declaration the core registry accepts.
    #[must_use]
    pub fn into_declaration(self) -> ToolDeclaration<ReadRequest> {
        ToolDeclaration::new(Self::NAME, Self::DESCRIPTION, Arc::new(self))
    }

    async fn run(&self, request: &ReadRequest) -> Result<ToolOutput> {
        validate(request)?;
        let pattern = match &request.pattern {
            Some(pattern) => Some(compile(pattern, request.ignore_case)?),
            None => None,
        };
        let bytes = self
            .files
            .read(&request.path, self.limits.max_file_bytes)
            .await?;
        let request_digest = Digest::of_json(&serde_json::to_value(request)?);
        let output = self.inspect(request, pattern.as_ref(), &bytes, request_digest);
        render::render(&output)
    }

    /// Turns the bytes on disk into the result, without deciding how to render
    /// it (FR-TOOL-READ-3).
    fn inspect(
        &self,
        request: &ReadRequest,
        pattern: Option<&Regex>,
        bytes: &[u8],
        request_digest: Digest,
    ) -> ReadOutput {
        let text_kind = classify(bytes);
        let text = String::from_utf8_lossy(bytes);
        let total_lines = count_lines(&text);
        let mut output = ReadOutput {
            path: request.path.clone(),
            text_kind,
            bytes: bytes.len(),
            total_lines,
            selected: 0,
            count_only: request.count_only,
            lines: Vec::new(),
            shown: 0,
            truncated: false,
            next_start: None,
            content_digest: Digest::of(bytes),
            request_digest,
        };
        if text_kind == TextKind::Binary {
            return output;
        }

        let selection = select(&text, request, pattern, &self.limits, total_lines);
        output.selected = selection.selected;
        if request.count_only {
            return output;
        }

        let emitted = emit(
            &text,
            &selection.rows,
            pattern,
            request.invert,
            &self.limits,
        );
        output.truncated = selection.capped || emitted.truncated;
        output.next_start = emitted
            .lines
            .last()
            .filter(|_| output.truncated)
            .map(|line| line.number.saturating_add(1));
        output.shown = emitted.lines.len();
        output.lines = emitted.lines;
        output
    }
}

impl Default for ReadTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl FnExecutor<ReadRequest, ToolOutput> for ReadTool {
    async fn call(&self, request: ReadRequest) -> Result<ToolOutput> {
        self.run(&request).await
    }
}

/// Convenience: build the suite's file reader as an erased function.
#[must_use]
pub fn read_tool() -> Arc<dyn norte_core::AnyFunction> {
    Arc::new(ReadTool::new().into_declaration())
}

/// One line the request selected, by 0-based index in the file.
#[derive(Clone, Copy, Debug)]
struct Row {
    index: usize,
    /// Whether the request selected it, as opposed to showing it as context.
    matched: bool,
}

/// Which lines a request selects, in file order.
#[derive(Debug, Default)]
struct Selection {
    /// The lines to show, capped by `max_matches` but not yet by the output.
    rows: Vec<Row>,
    /// How many lines the request selects across the whole window, cap or not.
    selected: usize,
    /// Whether rows the request selected are missing from `rows`: the match cap
    /// or the row budget left them out.
    capped: bool,
}

/// The lines actually rendered, under the output caps.
struct Emitted {
    lines: Vec<ReadLine>,
    /// Whether lines were left out of the result.
    truncated: bool,
}

/// Argument-level checks, run before the file is touched (FR-TOOL-READ-3).
fn validate(request: &ReadRequest) -> Result<()> {
    if request.path.as_os_str().is_empty() {
        return Err(Error::InvalidInput("read: a path is required".to_owned()));
    }
    if let Some(lines) = &request.lines {
        if lines.start == 0 {
            return Err(Error::InvalidInput(
                "read: lines.start is 1-based".to_owned(),
            ));
        }
        if lines.end.is_some_and(|end| end < lines.start) {
            return Err(Error::InvalidInput(format!(
                "read: lines.end comes before lines.start ({})",
                lines.start
            )));
        }
    }
    if request.tail == Some(0) {
        return Err(Error::InvalidInput(
            "read: tail must be at least 1 line".to_owned(),
        ));
    }
    if request.tail.is_some() && request.lines.is_some() {
        return Err(Error::InvalidInput(
            "read: use lines or tail, not both".to_owned(),
        ));
    }
    if request.tail.is_some() && request.pattern.is_some() {
        return Err(Error::InvalidInput(
            "read: use pattern or tail, not both".to_owned(),
        ));
    }
    match &request.pattern {
        Some(pattern) if pattern.is_empty() => Err(Error::InvalidInput(
            "read: the pattern is empty, so it would match every line".to_owned(),
        )),
        Some(pattern) if pattern.len() > MAX_PATTERN_BYTES => Err(Error::InvalidInput(format!(
            "read: the pattern is longer than {MAX_PATTERN_BYTES} bytes"
        ))),
        Some(pattern) if pattern.contains('\n') => Err(Error::InvalidInput(
            "read: the pattern cannot contain a line break; lines are matched one by one"
                .to_owned(),
        )),
        Some(_) => Ok(()),
        None => match request.needs_pattern() {
            Some(name) => Err(Error::InvalidInput(format!(
                "read: {name} needs a pattern to work on"
            ))),
            None => Ok(()),
        },
    }
}

/// The lines a request allows, 0-based and inclusive. `None` for an empty file.
#[cfg(test)]
#[path = "../../tests/unit/read/tests/mod.rs"]
mod tests;
