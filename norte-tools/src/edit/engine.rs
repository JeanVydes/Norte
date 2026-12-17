//! The engine's working types: what a call produced and what it may spend.

use crate::edit::types::{EditFailure, EditMatch};

/// What a request did: the text after every edit that applied, and the ones
/// that did not.
pub(crate) struct Attempt {
    pub(crate) content: String,
    pub(crate) matches: Vec<EditMatch>,
    pub(crate) failures: Vec<EditFailure>,
    /// Retry hints that do not belong in the serialized failures, such as a
    /// literal `\n` that probably meant a line break, by edit index.
    pub(crate) hints: Vec<(usize, String)>,
}

/// The engine's own result for one edit.
pub(crate) type MatchResult = Result<EditMatch, MatchError>;

/// Match failures can leave other edits intact. A hard file budget cannot.
pub(crate) enum MatchError {
    Match(EditFailure),
    FileSize(usize),
    Allocation(std::collections::TryReserveError),
}

impl From<EditFailure> for MatchError {
    fn from(failure: EditFailure) -> Self {
        Self::Match(failure)
    }
}

/// One window of source lines that could be the searched block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Candidate {
    pub(crate) score: f64,
    /// 0-based line number of the first line, in the file.
    pub(crate) first: usize,
    /// 0-based line number of the last line, in the file.
    pub(crate) last: usize,
}

/// Character comparisons one call may spend comparing a block with the file, so
/// a block that belongs nowhere cannot hold the executor — and the runtime it
/// runs on — for as long as it likes (FR-TOOL-EDIT-3).
const SCORING_BUDGET: usize = 32 * 1024 * 1024;

/// What one call may spend comparing a block with the file, so the work a
/// request can ask for is bounded before it starts (FR-TOOL-EDIT-3).
pub(crate) struct Budget {
    left: std::cell::Cell<usize>,
}

impl Budget {
    pub(crate) fn new() -> Self {
        Self {
            left: std::cell::Cell::new(SCORING_BUDGET),
        }
    }

    /// Charges `cost` character comparisons, and answers whether they were
    /// affordable: a comparison nobody can pay for is not made at all.
    pub(crate) fn charge(&self, cost: usize) -> bool {
        let left = self.left.get();
        if cost > left {
            return false;
        }
        self.left.set(left.saturating_sub(cost));
        true
    }
}
