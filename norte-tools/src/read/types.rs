//! The request, result and limits a read is expressed with.

use super::{Deserialize, Digest, JsonSchema, PathBuf, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
/// An inclusive, 1-based range of lines.
pub struct LineRange {
    /// The first line to read, 1-based.
    pub start: usize,
    /// The last line to read, 1-based and inclusive. Omitted reads to the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<usize>,
}

/// What to read out of one file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ReadRequest {
    /// The file to read.
    #[schemars(example = &"src/lib.rs")]
    pub path: PathBuf,
    /// A range of lines. Omitted reads from the first line, for as many lines
    /// as one result may show.
    #[schemars(
        description = "A range of lines. Omit it to read from the first line; the host decides how many lines one result may show.",
        example = serde_json::json!({"start": 1, "end": 40})
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<LineRange>,
    /// How many lines to take from the end of the file. Conflicts with `lines`
    /// and with `pattern`.
    #[schemars(
        description = "How many lines to take from the end of the file. Cannot be combined with a line range or a pattern."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail: Option<usize>,
    /// A regular expression, applied line by line. Only the lines it selects
    /// are shown; without `lines`, the whole file is searched.
    #[schemars(
        description = "A regular expression applied line by line. Only the lines it selects are shown; without a line range the whole file is searched.",
        example = &"fn main"
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// How many lines to show around each selected line. Needs `pattern`.
    #[schemars(
        description = "How many lines to show around each selected line. Only with a pattern."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<usize>,
    /// Select the lines that do *not* match the pattern instead. Needs
    /// `pattern`.
    #[schemars(
        description = "Select the lines that do not match the pattern instead. Only with a pattern."
    )]
    #[serde(default)]
    pub invert: bool,
    /// Match without regard to case. Needs `pattern`.
    #[schemars(description = "Match without regard to case. Only with a pattern.")]
    #[serde(default)]
    pub ignore_case: bool,
    /// Report how many lines the pattern selects, without showing them. Needs
    /// `pattern`.
    #[schemars(
        description = "Report how many lines the pattern selects instead of showing them. Only with a pattern."
    )]
    #[serde(default)]
    pub count_only: bool,
    /// How many selected lines to take at most. Needs `pattern`. Defaults to
    /// [`ReadLimits::max_matches`].
    #[schemars(
        description = "How many selected lines to show at most. Only with a pattern; the host caps it."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_matches: Option<usize>,
}

impl ReadRequest {
    /// The first argument that means something only alongside a pattern.
    pub(super) fn needs_pattern(&self) -> Option<&'static str> {
        if self.invert {
            return Some("invert");
        }
        if self.ignore_case {
            return Some("ignore_case");
        }
        if self.count_only {
            return Some("count_only");
        }
        if self.context.is_some() {
            return Some("context");
        }
        if self.max_matches.is_some() {
            return Some("max_matches");
        }
        None
    }

    /// A request that reads `path`, as much of it as one result may show.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            lines: None,
            tail: None,
            pattern: None,
            context: None,
            invert: false,
            ignore_case: false,
            count_only: false,
            max_matches: None,
        }
    }

    /// Reads a range of lines instead of the whole file.
    #[must_use]
    pub fn with_lines(mut self, range: LineRange) -> Self {
        self.lines = Some(range);
        self
    }

    /// Reads the last `tail` lines of the file.
    #[must_use]
    pub fn with_tail(mut self, tail: usize) -> Self {
        self.tail = Some(tail);
        self
    }

    /// Selects lines with a regular expression.
    #[must_use]
    pub fn with_pattern(mut self, pattern: impl Into<String>) -> Self {
        self.pattern = Some(pattern.into());
        self
    }

    /// Shows `context` lines around each selected line.
    #[must_use]
    pub fn with_context(mut self, context: usize) -> Self {
        self.context = Some(context);
        self
    }

    /// Selects the lines the pattern does *not* match instead.
    #[must_use]
    pub fn inverting_matches(mut self) -> Self {
        self.invert = true;
        self
    }

    /// Matches without regard to case.
    #[must_use]
    pub fn ignoring_case(mut self) -> Self {
        self.ignore_case = true;
        self
    }

    /// Counts the selected lines instead of showing them.
    #[must_use]
    pub fn counting_only(mut self) -> Self {
        self.count_only = true;
        self
    }

    /// Takes at most `max_matches` selected lines.
    #[must_use]
    pub fn with_max_matches(mut self, max_matches: usize) -> Self {
        self.max_matches = Some(max_matches);
        self
    }
}

/// What kind of content a file turned out to hold (FR-TOOL-READ-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TextKind {
    /// Valid UTF-8.
    Utf8,
    /// Not valid UTF-8 and not binary: shown, with replacement characters for
    /// the bytes that are not text.
    Lossy,
    /// Binary content, which is reported rather than shown.
    Binary,
}

/// One line of the result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadLine {
    /// 1-based line number in the file.
    pub number: usize,
    /// The text of the line, without its terminator and clipped to a readable
    /// width.
    pub text: String,
    /// Whether the request selected this line, as opposed to showing it as
    /// context around one that was selected.
    pub matched: bool,
    /// The capture groups of the first match on the line, from group 1 on; a
    /// group that did not participate is `None`. Empty when the line did not
    /// match the pattern, or the pattern has no groups. A group is clipped to
    /// [`ReadLimits::max_line_width`] like the line itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Option<String>>,
    /// The 1-based column the match starts at, counted in characters. Present
    /// only on a line the pattern matched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    /// Whether the text was clipped because the line is wider than
    /// [`ReadLimits::max_line_width`].
    pub truncated: bool,
}

/// What one read did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadOutput {
    /// The file the request named.
    pub path: PathBuf,
    /// Whether the file is text or binary.
    pub text_kind: TextKind,
    /// Bytes in the file.
    pub bytes: usize,
    /// Lines in the file, terminators not counted.
    pub total_lines: usize,
    /// How many lines the request selected, before the output caps: the lines
    /// of the range, or the lines the pattern selects — which, with `invert`,
    /// are the lines the pattern leaves alone.
    pub selected: usize,
    /// Whether the request asked for the count instead of the lines.
    pub count_only: bool,
    /// The lines shown, in file order, context included.
    pub lines: Vec<ReadLine>,
    /// How many lines [`Self::lines`] holds.
    pub shown: usize,
    /// Whether part of the selection was left out of this result.
    pub truncated: bool,
    /// First omitted row in the selected projection, 1-based. On unchanged
    /// content, resume with this `lines.start`, the same selection options
    /// and ending line, and no `tail`. A page ends only at a boundary the
    /// remaining window can select; if no such prefix fits, the read fails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_start: Option<usize>,
    /// Digest of the content the read worked from.
    pub content_digest: Digest,
    /// Digest of the request as the executor judged it.
    pub request_digest: Digest,
}

/// Bounds for the read executor (FR-TOOL-FILE-1, FR-TOOL-READ-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadLimits {
    /// Refuse to read a file larger than this.
    pub max_file_bytes: usize,
    /// Cap on the UTF-8 bytes of the rendered text, including notices and
    /// continuation. A read that cannot fit its report or make page progress
    /// returns a limit error. Structured metadata and wire framing are separate.
    pub max_output_bytes: usize,
    /// Cap on the lines one result shows. Zero is interpreted as one; the
    /// rendered byte limit still applies.
    pub max_lines: usize,
    /// Cap on matching lines shown, including context. Zero is raised to one.
    /// The total selected count still covers the entire requested window.
    pub max_matches: usize,
    /// Width a line is clipped to. Zero is raised to one.
    pub max_line_width: usize,
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 16 * 1024 * 1024,
            max_output_bytes: 64 * 1024,
            max_lines: 2000,
            max_matches: 200,
            max_line_width: 500,
        }
    }
}
