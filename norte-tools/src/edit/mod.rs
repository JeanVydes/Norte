//! The edit executor: search-and-replace over a text file, with a
//! whitespace-tolerant fallback and failures that show the lines that are
//! actually there (FR-TOOL-EDIT-1 .. FR-TOOL-EDIT-5).
//!
//! Edits run in order on a working copy. An ordinary match failure leaves
//! that copy intact for the remaining edits. Crossing the file byte limit
//! aborts the entire call without writing. Otherwise the executor writes
//! once if the final text differs from the original. When there is no
//! exact match, whitespace-tolerant and fuzzy matching can find a close
//! candidate or report the current text around it.

use std::sync::Arc;

use norte_core::{Digest, Error, FnExecutor, Result, ToolDeclaration, ToolMetadata, ToolOutput};

use crate::files::{FileSystem, LocalFileSystem};
use crate::fs::io_error;

mod engine;
mod matching;
mod reporting;
mod textual;
mod types;

use engine::{Attempt, Budget, MatchError};
use matching::apply_one;
use reporting::{escape_hint, render};
pub use types::{
    EditCode, EditFailure, EditFailureReason, EditLimits, EditMatch, EditOutcome, EditRequest,
    EditSpec, MatchKind, Snippet,
};

/// Changes a text file by search and replace (FR-TOOL-EDIT-1).
///
/// The path comes from the request: what may be edited is the host's policy
/// (FR-POL-1), not the executor's business.
#[norte_core::tool(
    name = "edit",
    description = "Change a text file with search and replace. Use old for the text to find and new for its replacement. The replacement has to differ from the matched text. Keep old to the few lines that make it unique. Use occurrence only to select among repeated exact matches, counted from 1 in file order. Without an exact match, a sufficiently close unique block can still apply. Edits run in order. A failed match does not stop later edits. If an edit exceeds the file byte limit, the whole call is refused without writing. Otherwise the file is written once only if the final text differs. Check written in the result to see whether the file changed."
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
        } = self.apply(&before, request)?;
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

    /// Tries each edit in order on a working copy, keeping the successful
    /// changes and each failure's evidence for a retry.
    fn apply(&self, before: &str, request: &EditRequest) -> Result<Attempt> {
        let budget = Budget::new();
        let mut content = before.to_owned();
        let mut matches = Vec::with_capacity(request.edits.len());
        let mut failures = Vec::new();
        let mut hints = Vec::new();
        for (index, spec) in request.edits.iter().enumerate() {
            match apply_one(&mut content, index, spec, &self.limits, &budget) {
                Ok(entry) => matches.push(entry),
                Err(MatchError::FileSize(limit)) => {
                    return Err(Error::LimitExceeded {
                        what: request.path.display().to_string(),
                        limit,
                    });
                }
                Err(MatchError::Allocation(error)) => {
                    return Err(std::io::Error::new(std::io::ErrorKind::OutOfMemory, error).into());
                }
                Err(MatchError::Match(failure)) => {
                    if failure.reason == EditFailureReason::NoMatch {
                        if let Some(hint) = escape_hint(&spec.old, &content) {
                            hints.push((index, hint));
                        }
                    }
                    failures.push(failure);
                }
            }
        }
        Ok(Attempt {
            content,
            matches,
            failures,
            hints,
        })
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
