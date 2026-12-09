//! Native asynchronous batch inference. Submission is a non-idempotent remote
//! effect; dropping a caller's future does not cancel an accepted job.
mod results;
pub use results::{BatchDelivery, BatchResults, JsonlResults};
mod control;
pub use control::{BatchControl, BoundBatch, bind_batch_input};
mod stream;
use crate::{
    Error, ProviderFileRef, Result,
    operation::{JobPhase, JobRef},
};
pub use stream::{BatchBody, PreparedRows, ResultLimits, ResultStream, stream_jsonl};

/// Caller-chosen correlation key. Result order need not match submission order.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ItemId(String);

impl ItemId {
    /// Constructs a nonempty correlation key without control characters.
    ///
    /// # Errors
    ///
    /// Returns invalid input when the key is blank, oversized or contains controls.
    pub fn new(id: impl Into<String>) -> Result<Self> {
        let id = id.into();
        if id.trim().is_empty() || id.len() > 512 || id.chars().any(char::is_control) {
            return Err(Error::InvalidInput(
                "invalid batch item correlation key".into(),
            ));
        }
        Ok(Self(id))
    }
    /// Unmodified wire identifier.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Counts reported by the provider; absent is not zero.
#[derive(Debug, Default)]
pub struct BatchCounts {
    /// Number of submitted items.
    pub total: Option<u64>,
    /// Items that returned successful results.
    pub succeeded: Option<u64>,
    /// Items that returned provider errors.
    pub failed: Option<u64>,
    /// Items the provider cancelled.
    pub cancelled: Option<u64>,
    /// Items past their processing deadline.
    pub expired: Option<u64>,
}

/// Provider snapshot, not a prediction of eventual success.
#[derive(Debug)]
pub struct BatchJob {
    /// Persistent, scoped provider identifier.
    pub reference: JobRef,
    /// Normalized job-level status, independent of any individual result.
    pub phase: Option<JobPhase>,
    /// Original status spelling.
    pub native_status: Option<String>,
    /// Item-level progress where reported.
    pub counts: BatchCounts,
    /// Successful output artifact, when exposed as a provider file.
    pub output: Option<ProviderFileRef>,
    /// Object-storage output prefix, never a signed download URL.
    pub storage_output: Option<String>,
    /// Failed items artifact, when exposed as a provider file.
    pub errors: Option<ProviderFileRef>,
}

/// A single listing page. Cursors are not resource addresses.
#[derive(Debug)]
pub struct BatchPage {
    /// Jobs in provider order.
    pub jobs: Vec<BatchJob>,
    /// Opaque continuation cursor; absent at end of listing.
    pub next: Option<String>,
}

/// Native lifecycle. Each protocol owns its submission representation: a
/// file, inline encoded requests and a remote object manifest are not interchangeable.
#[async_trait::async_trait]
pub trait NativeBatch: Send + Sync {
    /// Provider-native input with a checked model/file namespace at submission.
    type Input: Send;
    /// Creates one remote batch; a failed transport does not guarantee no job was created.
    async fn submit(&self, input: Self::Input) -> Result<BatchJob>;
    /// Retrieves one remote snapshot without polling.
    async fn retrieve(&self, job: &JobRef) -> Result<BatchJob>;
    /// Reads one bounded page without auto-following cursors.
    async fn list(&self, after: Option<&str>, limit: u8) -> Result<BatchPage>;
    /// Requests remote cancellation. The returned phase need not be terminal.
    async fn cancel(&self, job: &JobRef) -> Result<BatchJob>;
}

/// One structured input paired with its caller's correlation key.
pub struct BatchItem<R = crate::ModelRequest> {
    /// Key echoed by the provider, independent of result ordering.
    pub id: ItemId,
    /// Typed operation input, encoded by the selected protocol adapter.
    pub request: R,
}

/// A correlated item; a successful job can still contain failed items.
#[derive(Debug)]
pub struct ItemResult<T> {
    /// Caller-chosen id echoed by the remote execution.
    pub id: ItemId,
    /// The item's own outcome.
    pub outcome: ItemOutcome<T>,
}

/// Native item outcome; errors are not empty successful responses.
#[derive(Debug)]
pub enum ItemOutcome<T> {
    /// Provider-specific output before any lossy normalization.
    Succeeded(T),
    /// Native error code and diagnostic (do not log blindly).
    Failed {
        /// Provider-reported error category.
        code: String,
        /// Provider-supplied diagnostic text.
        message: String,
    },
    /// Item was cancelled at the provider.
    Cancelled,
    /// Item expired before completing.
    Expired,
}

/// Parses an in-memory result file under the default [`ResultLimits`].
/// For a download body use [`stream_jsonl`] instead of buffering the file.
///
/// # Errors
/// Rejects oversized lines, excess records, malformed rows and duplicate IDs.
pub fn decode_jsonl<T>(
    bytes: &[u8],
    decode: impl FnMut(&[u8]) -> Result<ItemResult<T>>,
) -> Result<Vec<ItemResult<T>>> {
    decode_jsonl_with_limits(bytes, ResultLimits::default(), decode)
}

/// Parses in-memory JSONL with the same per-line and record limits as [`stream_jsonl`].
/// Callers own the input buffer and must separately bound its aggregate size.
///
/// # Errors
/// Rejects oversized lines, excess records, malformed rows and duplicate IDs.
pub fn decode_jsonl_with_limits<T>(
    bytes: &[u8],
    limits: ResultLimits,
    mut decode: impl FnMut(&[u8]) -> Result<ItemResult<T>>,
) -> Result<Vec<ItemResult<T>>> {
    let mut seen = std::collections::BTreeSet::new();
    let mut results = Vec::new();
    for line in bytes.split(|b| *b == b'\n') {
        limits.check_line(0, line.len())?;
        if let Some(item) = limits.decode_line(&mut seen, line, &mut decode)? {
            results.push(item);
        }
    }
    Ok(results)
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;

mod manifest;
pub use manifest::{FileOperation, Submission};
