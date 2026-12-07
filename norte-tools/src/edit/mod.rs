//! The edit executor: search-and-replace over a text file, with a
//! whitespace-tolerant fallback and failures that show the lines that are
//! actually there (FR-TOOL-EDIT-1 .. FR-TOOL-EDIT-5).
//!
//! Every edit is applied to the file in memory and the file is written once, so
//! a request that fails on its third pair leaves the file byte-identical. When a
//! block does not match exactly, the executor compares whole lines with
//! whitespace runs collapsed; a block off by indentation alone therefore still
//! lands, and an edit that is too far off comes back as a failure carrying the
//! current text around the closest candidate, for the model to retry with.

use std::cmp::Ordering;
use std::path::PathBuf;
use std::sync::Arc;

use norte_core::{
    Digest, Error, FnExecutor, Part, Result, ToolDeclaration, ToolMetadata, ToolOutput,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::files::{FileSystem, LocalFileSystem};
use crate::fs::io_error;
use crate::text::{clip, escape};

mod matching;
mod reporting;
mod textual;

use matching::apply_one;
use reporting::{escape_hint, render, snippet};
use textual::{
    as_f64, eol_at, line_of, line_starts, line_texts, normalize_newlines, normalized_block,
    normalized_source, reindent, scored_similarity, splice_lines,
};

/// Matches scanned before a search counts as common rather than unique.
const MAX_OCCURRENCES: usize = 32;
/// Windows scored before a fallback is refused as ambiguous.
const MAX_ANCHORS: usize = 16;
/// Regions reported in a failure.
const REPORTED_SNIPPETS: usize = 5;
/// Lines shown of one reported region.
const MAX_SNIPPET_LINES: usize = 40;
/// Extra context around repeated exact matches, where the surrounding code can
/// tell the occurrences apart.
const AMBIGUOUS_CONTEXT_LINES: usize = 8;
/// Width of one reported line.
const MAX_LINE_WIDTH: usize = 200;
/// Character comparisons one call may spend comparing a block with the file, so
/// a block that belongs nowhere cannot hold the executor — and the runtime it
/// runs on — for as long as it likes (FR-TOOL-EDIT-3).
const SCORING_BUDGET: usize = 32 * 1024 * 1024;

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

/// Changes a text file by search and replace (FR-TOOL-EDIT-1).
///
/// The path comes from the request: what may be edited is the host's policy
/// (FR-POL-1), not the executor's business.
#[norte_core::tool(
    name = "edit",
    description = "Change a text file with search and replace. Each edit's search has to match exactly once, and its replace has to differ from it: an edit that would leave the file as it is fails. Keep search to the few lines that make it unique rather than copying a large block. A block that differs only in indentation or whitespace still applies. Nothing is written unless every edit applies. A failure reports the lines around the closest region, so the next attempt can be exact."
)]
pub struct EditTool {
    limits: EditLimits,
    files: Arc<dyn FileSystem>,
}

impl EditTool {
    /// An edit tool with the default limits.
    #[must_use]
    pub fn new() -> Self {
        Self {
            limits: EditLimits::default(),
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

    /// Sets the bounds on what may be edited.
    #[must_use]
    pub fn with_limits(mut self, limits: EditLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Turns the tool into a declaration the core registry accepts.
    #[must_use]
    pub fn into_declaration(self) -> ToolDeclaration<EditRequest> {
        ToolDeclaration::new(Self::NAME, Self::DESCRIPTION, Arc::new(self))
    }

    async fn run(&self, request: &EditRequest) -> Result<ToolOutput> {
        validate(request, &self.limits)?;
        let before = String::from_utf8(
            self.files
                .read(&request.path, self.limits.max_file_bytes)
                .await?,
        )
        .map_err(|_| {
            Error::InvalidInput(format!("{} is not valid UTF-8", request.path.display()))
        })?;
        let before_digest = Digest::of(before.as_bytes());
        let request_digest = Digest::of_json(&serde_json::to_value(request)?);
        let Attempt {
            content,
            matches,
            failures,
            hints,
        } = self.apply(&before, request);
        let changed = content != before;
        if changed {
            ensure_unchanged(
                &*self.files,
                &request.path,
                &before_digest,
                self.limits.max_file_bytes,
            )
            .await?;
            self.files.write(&request.path, content.as_bytes()).await?;
        }
        let code = if failures.is_empty() {
            if changed {
                EditCode::Applied
            } else {
                EditCode::Unchanged
            }
        } else if matches.is_empty() {
            failures
                .first()
                .map_or(EditCode::Partial, |failure| code_of(failure.reason))
        } else {
            EditCode::Partial
        };
        let outcome = EditOutcome {
            code,
            path: request.path.clone(),
            matches,
            failures,
            written: changed,
            total_lines: content.lines().count(),
            bytes: content.len(),
            content_digest: Digest::of(content.as_bytes()),
            before_digest,
            request_digest,
        };
        render(&outcome, &hints)
    }

    /// Applies every edit to an in-memory copy, or reports the first one that
    /// does not apply (FR-TOOL-EDIT-1).
    ///
    /// The rejection is returned by value because it is the answer, not an
    /// error: a failure carries the snippets the model reads to retry. Boxing it
    /// would put an allocation on the path of every failed edit to satisfy a
    /// size lint, and the type is bounded — a handful of snippets and a hint.
    /// Applies every edit it can, in order, and reports the ones it could not.
    ///
    /// One bad pair does not stop the batch: the edits after it are applied to
    /// the text the ones before it left, and each failure comes back with its
    /// own reason and evidence. The file is written with whatever applied, and
    /// the report says both what was done and what was not.
    fn apply(&self, before: &str, request: &EditRequest) -> Attempt {
        let budget = Budget::new();
        let mut content = before.to_owned();
        let mut matches = Vec::with_capacity(request.edits.len());
        let mut failures = Vec::new();
        let mut hints = Vec::new();
        for (index, spec) in request.edits.iter().enumerate() {
            match apply_one(&mut content, index, spec, &self.limits, &budget) {
                Ok(entry) => matches.push(entry),
                Err(failure) => {
                    if failure.reason == EditFailureReason::NoMatch {
                        if let Some(hint) = escape_hint(&spec.old, &content) {
                            hints.push((index, hint));
                        }
                    }
                    failures.push(failure);
                }
            }
        }
        Attempt {
            content,
            matches,
            failures,
            hints,
        }
    }
}

impl Default for EditTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl FnExecutor<EditRequest, ToolOutput> for EditTool {
    async fn call(&self, request: EditRequest) -> Result<ToolOutput> {
        self.run(&request).await
    }
}

/// Convenience: build the suite's file editor as an erased function.
#[must_use]
pub fn edit_tool() -> Arc<dyn norte_core::AnyFunction> {
    Arc::new(EditTool::new().into_declaration())
}

/// What a request did: the text after every edit that applied, and the ones
/// that did not.
struct Attempt {
    content: String,
    matches: Vec<EditMatch>,
    failures: Vec<EditFailure>,
    /// Retry hints that do not belong in the serialized failures, such as a
    /// literal `\n` that probably meant a line break, by edit index.
    hints: Vec<(usize, String)>,
}

/// The engine's own result for one edit.
type MatchResult = std::result::Result<EditMatch, EditFailure>;

/// One window of source lines that could be the searched block.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    score: f64,
    /// 0-based line number of the first line, in the file.
    first: usize,
    /// 0-based line number of the last line, in the file.
    last: usize,
    /// Where the window starts in the normalised source, which is what lines
    /// the block's own lines were compared with.
    start: usize,
}

/// Argument-level checks, run before the file is read (FR-TOOL-EDIT-2).
fn validate(request: &EditRequest, limits: &EditLimits) -> Result<()> {
    if request.path.as_os_str().is_empty() {
        return Err(Error::InvalidInput("edit: a path is required".to_owned()));
    }
    if request.edits.is_empty() {
        return Err(Error::InvalidInput(
            "edit: at least one edit is required".to_owned(),
        ));
    }
    if request.edits.len() > limits.max_edits {
        return Err(Error::InvalidInput(format!(
            "edit: {} edits in one call is over the limit of {}",
            request.edits.len(),
            limits.max_edits
        )));
    }
    for (index, spec) in request.edits.iter().enumerate() {
        if spec.old.is_empty() {
            return Err(Error::InvalidInput(format!(
                "edit: edit {index} has an empty search block"
            )));
        }
        if spec.old.len() > limits.max_block_bytes || spec.new.len() > limits.max_block_bytes {
            return Err(Error::InvalidInput(format!(
                "edit: edit {index} has a block over the limit of {} bytes",
                limits.max_block_bytes
            )));
        }
        // Counting from one, as the file numbers them. A zero is a request that
        // meant to say "the first" and said something else.
        if spec.occurrence == Some(0) {
            return Err(Error::InvalidInput(format!(
                "edit: edit {index} asks for occurrence 0; occurrences are counted from 1"
            )));
        }
    }
    Ok(())
}

/// What one call may spend comparing a block with the file, so the work a
/// request can ask for is bounded before it starts (FR-TOOL-EDIT-3).
struct Budget {
    left: std::cell::Cell<usize>,
}

impl Budget {
    fn new() -> Self {
        Self {
            left: std::cell::Cell::new(SCORING_BUDGET),
        }
    }

    /// Charges `cost` character comparisons, and answers whether they were
    /// affordable: a comparison nobody can pay for is not made at all.
    fn charge(&self, cost: usize) -> bool {
        let left = self.left.get();
        if cost > left {
            return false;
        }
        self.left.set(left.saturating_sub(cost));
        true
    }
}

/// Refuses to write when the file changed between the read that the edit was
/// prepared from and the write.
///
/// The window is narrowed, not closed: two writers can pass this check at the
/// same time, and only a lock or an atomic compare-and-swap would close it.
/// What it buys is detection — a version that is no longer there is not
/// silently overwritten — and what the model is told is to read the file again,
/// never that the edit landed.
async fn ensure_unchanged(
    files: &dyn FileSystem,
    path: &std::path::Path,
    before: &Digest,
    max_bytes: usize,
) -> Result<()> {
    let now = Digest::of(&files.read(path, max_bytes).await?);
    if now == *before {
        return Ok(());
    }
    Err(io_error(
        path,
        &std::io::Error::other(
            "the file changed while the edit was being prepared, so nothing was written; \
             read it again and retry",
        ),
    ))
}

fn code_of(reason: EditFailureReason) -> EditCode {
    match reason {
        EditFailureReason::NoMatch => EditCode::NoMatch,
        EditFailureReason::Unchanged => EditCode::Unchanged,
        // A number the file does not have is the ambiguous family: the block
        // matched, and the request did not say which match it meant. Why it did
        // not is in the reason.
        EditFailureReason::Ambiguous | EditFailureReason::NoSuchOccurrence => EditCode::Ambiguous,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/edit/tests/mod.rs"]
mod tests;
