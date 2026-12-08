//! The request and result types of an edit call, and the bounds it is judged
//! against.

use std::path::PathBuf;

use norte_core::Digest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One search-and-replace pair.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(description = "One search-and-replace pair. search and replace must differ.")]
pub struct EditSpec {
    /// The text to find, exactly once in the file.
    #[schemars(
        description = "The text to find. It has to match exactly once; keep it to the few lines that make it unique instead of copying a large block. When nothing matches exactly, a block that differs only in whitespace still applies."
    )]
    pub old: String,
    /// What replaces it; it has to differ from `old`.
    #[schemars(
        description = "The new text that replaces old. It must differ from old: an edit that would leave the file as it is fails. An empty string deletes the block."
    )]
    pub new: String,
    /// Which of several identical places to change, counting from one.
    ///
    /// Only needed when `search` matches more than once, which is the case the
    /// tool otherwise refuses: two identical lines a file apart are a block that
    /// cannot be told from its twin by any amount of surrounding context. Naming
    /// the occurrence is what saves copying twenty lines of neighbourhood to
    /// disambiguate something the file already numbers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Which occurrence to change when search matches more than once, counting from 1 in the order they appear in the file. Leave it out when search is unique; the failure lists the occurrences when it is not."
    )]
    pub occurrence: Option<usize>,
}

impl EditSpec {
    /// A pair that finds `old` and puts `new` in its place.
    #[must_use]
    pub fn new(old: impl Into<String>, new: impl Into<String>) -> Self {
        Self {
            old: old.into(),
            new: new.into(),
            occurrence: None,
        }
    }

    /// The same pair, aimed at the `nth` of several identical places.
    #[must_use]
    pub fn nth(mut self, nth: usize) -> Self {
        self.occurrence = Some(nth);
        self
    }
}

/// The edits to apply to one file, in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(description = "The edits to apply to one file, in order.")]
#[non_exhaustive]
pub struct EditRequest {
    /// The file to edit.
    #[schemars(description = "The file to edit.", example = &"src/main.rs")]
    pub path: PathBuf,
    /// Applied in order, each one over the result of the previous.
    #[schemars(
        description = "Applied in order, each one over the result of the previous. Nothing is written unless every edit applies and changes the file.",
        example = serde_json::json!([{"search": "let x = 1;", "replace": "let x = 2;"}])
    )]
    pub edits: Vec<EditSpec>,
}

impl EditRequest {
    /// A request that applies one pair to `path`.
    #[must_use]
    pub fn new(
        path: impl Into<PathBuf>,
        search: impl Into<String>,
        replace: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            edits: vec![EditSpec::new(search, replace)],
        }
    }

    /// Adds a pair, applied after the ones already there.
    #[must_use]
    pub fn with_edit(mut self, search: impl Into<String>, replace: impl Into<String>) -> Self {
        self.edits.push(EditSpec::new(search, replace));
        self
    }

    /// Adds a pair aimed at one of several identical places.
    #[must_use]
    pub fn with_nth_edit(
        mut self,
        search: impl Into<String>,
        replace: impl Into<String>,
        nth: usize,
    ) -> Self {
        self.edits.push(EditSpec::new(search, replace).nth(nth));
        self
    }
}

/// The outcome code of an edit request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EditCode {
    /// Every edit applied and the file was written.
    Applied,
    /// Some edits applied and the file was written with them. The ones that
    /// did not are in `failures`, each with its own reason and evidence.
    Partial,
    /// An edit, or the request as a whole, would have left the file exactly as
    /// it was. That is never what an edit is for, so it is a failure the model
    /// is told about, not a success with nothing in it. Nothing was written.
    Unchanged,
    /// No block was close enough, or none matched at all. Nothing was written.
    NoMatch,
    /// A block matched in more than one place, or in several equally close
    /// ones. Nothing was written.
    Ambiguous,
}

/// How an edit's search was matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MatchKind {
    /// The block matched byte for byte, once.
    Exact,
    /// The block matched once up to whitespace, which makes the two texts
    /// identical once whitespace runs are collapsed.
    Whitespace,
    /// The block matched once with a similarity above the threshold.
    Fuzzy,
}

/// Where an edit landed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditMatch {
    /// Index of the edit in the request.
    pub edit: usize,
    /// How the block was matched.
    pub kind: MatchKind,
    /// 1-based first line of the replaced block, in the file as the edits
    /// before this one would have left it.
    pub start_line: usize,
    /// 1-based last line of the replaced block, in the same state.
    pub end_line: usize,
    /// Similarity of the searched block to the block that was there: `1.0` for
    /// an exact match.
    pub confidence: f64,
}

/// The lines around a candidate, for a model that has to retry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    /// 1-based number of the first line. The numbers are those of the text the
    /// edit was applied to: the file itself when the call failed on its first
    /// edit, and the file as the earlier edits of the same call would have left
    /// it otherwise.
    pub start_line: usize,
    /// The lines, without terminators, with the characters a terminal would act
    /// on escaped and clipped to a readable width — a trailing `…` marks a line
    /// the width cut.
    pub lines: Vec<String>,
    /// Lines of the region that were left out for being too long.
    pub skipped: usize,
}

/// Why an edit failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EditFailureReason {
    /// Nothing matched exactly and no block was close enough.
    NoMatch,
    /// The block, or several equally close blocks, matched in more than one
    /// place.
    Ambiguous,
    /// The block matched once, but its replacement is what the file already
    /// has there, so the edit would change nothing.
    Unchanged,
    /// The request named an occurrence the file does not have: it asked for the
    /// fourth of three.
    NoSuchOccurrence,
}

/// Why an edit did not apply, with the evidence to retry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditFailure {
    /// Index of the edit that failed.
    pub edit: usize,
    /// The reason the edit failed.
    pub reason: EditFailureReason,
    /// How many lines the searched block has, blank lines excluded.
    pub search_lines: usize,
    /// How many places matched the block, or tied with the closest one: zero
    /// when nothing matched, and a count past the executor's anchor cap means
    /// "that many or more".
    pub occurrences: usize,
    /// The occurrence the request asked for, when it asked for one and the file
    /// does not have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_occurrence: Option<usize>,
    /// Similarity of the best candidate to the searched block, when one was
    /// found at all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    /// The text around the places that mattered, taken from the copy the edit
    /// was applied to (see [`Snippet::start_line`]).
    pub candidates: Vec<Snippet>,
}

/// What one edit request did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditOutcome {
    /// The outcome code.
    pub code: EditCode,
    /// The file the request named.
    pub path: PathBuf,
    /// The edits that matched, in order. On a failure, the ones before it.
    pub matches: Vec<EditMatch>,
    /// The evidence for a retry, one entry per edit that did not apply.
    ///
    /// Empty on [`EditCode::Applied`]. An [`EditCode::Unchanged`] whose edits
    /// each changed something but together cancelled out has no single edit to
    /// blame, so it carries one entry naming the request as a whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<EditFailure>,
    /// Whether the file on disk was rewritten: false on any failure, including
    /// [`EditCode::Unchanged`], so a no-op is never told to the model as a
    /// change.
    pub written: bool,
    /// Lines and bytes of the file after the call, written or not.
    pub total_lines: usize,
    /// Bytes in the file after the call.
    pub bytes: usize,
    /// Digest of the content the call worked from, whatever the outcome, so a
    /// host correlating its own records can tell which version an edit replaced.
    pub before_digest: Digest,
    /// Digest of the file the call left, written or not.
    pub content_digest: Digest,
    /// Digest of the request as the executor judged it.
    pub request_digest: Digest,
}

/// Bounds for the edit executor (FR-TOOL-EDIT-2, FR-TOOL-EDIT-3,
/// FR-TOOL-FILE-1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditLimits {
    /// Refuse to edit a file larger than this.
    pub max_file_bytes: usize,
    /// How many lines of context a failure shows around a candidate.
    pub context_lines: usize,
    /// Similarity a block that is not an exact match needs to apply, between
    /// `0.0` and `1.0`. `None` disables the fallback and leaves only exact,
    /// unique matches. `Some(1.0)`, the default, is what the tool tells the
    /// model: a block that differs only in indentation or whitespace applies,
    /// and one that differs in content does not — a lower value also accepts a
    /// block that far off, which is a host's decision to make, not a default.
    ///
    /// A value outside `0.0 ..= 1.0` is read as `1.0`, and a value that is not
    /// a number as `None`: a threshold is a bound on how wrong a block may be,
    /// and it cannot be widened by asking for more than the maximum.
    pub fuzzy_threshold: Option<f64>,
    /// Refuse a `search` or a `replace` longer than this, so one edit cannot
    /// carry a block nobody could match and no comparison has to be paid for
    /// that could not have succeeded.
    pub max_block_bytes: usize,
    /// Refuse a request with more edits than this.
    pub max_edits: usize,
}

impl Default for EditLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: 4 * 1024 * 1024,
            context_lines: 3,
            fuzzy_threshold: Some(1.0),
            max_block_bytes: 16 * 1024,
            max_edits: 64,
        }
    }
}
