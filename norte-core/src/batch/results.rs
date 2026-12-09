//! Result delivery is independent of submission and lifecycle control.
use super::{BatchJob, ItemOutcome, ItemResult, ResultLimits, ResultStream, stream_jsonl};
use crate::Result;

/// What the source actually returned, without inventing an empty result set or polling.
pub enum BatchDelivery<T> {
    /// Correlated results. A known empty inline array is a stream with zero items.
    Items(ResultStream<T>),
    /// No item body was returned. The actual snapshot retains the phase and any
    /// Files or external-storage output; a host decides whether to wait or obtain it.
    Snapshot(Box<BatchJob>),
}

impl<T> ItemResult<T> {
    /// Transform only a successful item, keeping its correlation ID and native failure unchanged.
    ///
    /// # Errors
    /// Propagates the conversion error; it is not a provider-reported item failure.
    pub fn try_map<U>(self, convert: impl FnOnce(T) -> Result<U>) -> Result<ItemResult<U>> {
        let outcome = match self.outcome {
            ItemOutcome::Succeeded(value) => ItemOutcome::Succeeded(convert(value)?),
            ItemOutcome::Failed { code, message } => ItemOutcome::Failed { code, message },
            ItemOutcome::Cancelled => ItemOutcome::Cancelled,
            ItemOutcome::Expired => ItemOutcome::Expired,
        };
        Ok(ItemResult {
            id: self.id,
            outcome,
        })
    }
}
impl<T: Send + 'static> BatchDelivery<T> {
    /// Project successful rows on demand. A snapshot and unsuccessful rows retain
    /// their original meaning; malformed outputs remain errors on the stream.
    #[must_use]
    pub fn try_map<U: Send + 'static>(
        self,
        mut convert: impl FnMut(T) -> Result<U> + Send + 'static,
    ) -> BatchDelivery<U> {
        use futures_util::StreamExt as _;
        match self {
            Self::Items(items) => {
                BatchDelivery::Items(Box::pin(items.map(move |row| row?.try_map(&mut convert))))
            }
            Self::Snapshot(job) => BatchDelivery::Snapshot(job),
        }
    }
}

/// Opens correlated items under caller-supplied bounds, preserving the bound reader’s output type.
///
/// A job-backed reader checks its bound account before opening a native
/// endpoint. A file-backed reader accepts bytes already obtained through
/// a scoped Files or storage client. This port does not poll or change jobs.
#[async_trait::async_trait]
pub trait BatchResults: Send + Sync {
    /// What authorizes or supplies this read, such as a scoped job reference or an owned body.
    type Source: Send;
    /// The successful item at this port (such as a portable generation message); item failures and cancellations stay in [`ItemOutcome`](super::ItemOutcome).
    type Output: Send;
    /// Open once. A source failure is distinct from a rejected item; dropping
    /// the returned stream releases its body, not the remote job.
    ///
    /// # Errors
    /// A scoped read can reject ownership, transport, malformed data or bounds.
    /// A streaming source can also report a later read or row error when polled.
    async fn open_results(
        &self,
        source: Self::Source,
        limits: ResultLimits,
    ) -> Result<BatchDelivery<Self::Output>>;
}

/// A bounded JSONL reader for an *already acquired* body. Bind the existing
/// native row decoder once; this port neither resolves URLs nor downloads files.
pub struct JsonlResults<T>(fn(&[u8]) -> Result<ItemResult<T>>);
impl<T> JsonlResults<T> {
    /// Bind the result-row codec for the submission's native endpoint.
    #[must_use]
    pub fn new(decode: fn(&[u8]) -> Result<ItemResult<T>>) -> Self {
        Self(decode)
    }
}
#[async_trait::async_trait]
impl<T: Send + 'static> BatchResults for JsonlResults<T> {
    type Source = norte_types::ByteStream<crate::Error>;
    type Output = T;
    async fn open_results(
        &self,
        source: Self::Source,
        limits: ResultLimits,
    ) -> Result<BatchDelivery<T>> {
        Ok(BatchDelivery::Items(stream_jsonl(source, limits, self.0)))
    }
}
