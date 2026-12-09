//! Submission-independent lifecycle and source adaptation for native batch jobs.
use super::{BatchDelivery, BatchJob, BatchPage, BatchResults, NativeBatch, ResultLimits};
use crate::{Result, operation::JobRef};
use std::marker::PhantomData;

/// Erased native lifecycle. Retrieving an existing job never requires the
/// caller to know how its input was submitted. The host must route the
/// reference to its originating control port; this trait does not discover it.
#[async_trait::async_trait]
pub trait BatchControl: Send + Sync {
    /// Read one job in the bound account and operation namespace.
    async fn snapshot(&self, job: &JobRef) -> Result<BatchJob>;
    /// Request cancellation; this may not be a terminal response.
    async fn request_cancel(&self, job: &JobRef) -> Result<BatchJob>;
    /// List one page without implicit polling or auto-pagination.
    async fn page_of_jobs(&self, after: Option<&str>, limit: u8) -> Result<BatchPage>;
}
#[async_trait::async_trait]
impl<B: NativeBatch + ?Sized> BatchControl for B {
    async fn snapshot(&self, job: &JobRef) -> Result<BatchJob> {
        self.retrieve(job).await
    }
    async fn request_cancel(&self, job: &JobRef) -> Result<BatchJob> {
        self.cancel(job).await
    }
    async fn page_of_jobs(&self, after: Option<&str>, limit: u8) -> Result<BatchPage> {
        self.list(after, limit).await
    }
}
/// A port accepting a host-chosen neutral input. Protocol-only options (a
/// named job, target operation, manifest role or output prefix) are bound
/// once at composition time, not reconstructed by application callers.
pub struct BoundBatch<B, F, I> {
    inner: B,
    prepare: F,
    input: PhantomData<fn(I)>,
}
/// Adapt a submission shape without performing I/O or emulating batching.
/// Common inputs include a vector of inline batch items or a scoped file.
pub fn bind_batch_input<B, I, F>(inner: B, prepare: F) -> BoundBatch<B, F, I>
where
    B: NativeBatch,
    F: Fn(I) -> Result<B::Input> + Send + Sync,
{
    BoundBatch {
        inner,
        prepare,
        input: PhantomData,
    }
}
#[async_trait::async_trait]
impl<B, F, I> NativeBatch for BoundBatch<B, F, I>
where
    B: NativeBatch,
    F: Fn(I) -> Result<B::Input> + Send + Sync,
    I: Send + 'static,
{
    type Input = I;
    async fn submit(&self, input: I) -> Result<BatchJob> {
        self.inner.submit((self.prepare)(input)?).await
    }
    async fn retrieve(&self, job: &JobRef) -> Result<BatchJob> {
        self.inner.retrieve(job).await
    }
    async fn cancel(&self, job: &JobRef) -> Result<BatchJob> {
        self.inner.cancel(job).await
    }
    async fn list(&self, after: Option<&str>, limit: u8) -> Result<BatchPage> {
        self.inner.list(after, limit).await
    }
}

#[async_trait::async_trait]
impl<B: BatchResults, F: Send + Sync, I> BatchResults for BoundBatch<B, F, I> {
    type Source = B::Source;
    type Output = B::Output;
    async fn open_results(
        &self,
        source: Self::Source,
        limits: ResultLimits,
    ) -> Result<BatchDelivery<Self::Output>> {
        self.inner.open_results(source, limits).await
    }
}
