//! Common authenticated file-job transport. The injected protocol owns every native payload shape.
use crate::{
    HttpMethod, HttpRequest, HttpTransport, VendorProfile,
    ported::{check_status, read_bounded},
};
use norte_core::{
    Error, ModelRef, ProviderFileRef, Result,
    batch::{BatchCounts, BatchJob, BatchPage, NativeBatch, Submission},
    operation::{InferenceOperation, JobPhase, JobRef},
};

pub use snapshot::Snapshot;
use std::sync::Arc;
/// Wire-specific request, response and pagination behavior for native file batch jobs.
pub trait FileProtocol: Send + Sync {
    /// Whether this native file wire understands a profile-defined deviation.
    fn supports_quirk(&self, _: &crate::Quirk) -> bool {
        false
    }
    /// Encode one validated native manifest submission.
    ///
    /// # Errors
    /// Reports unsupported input, invalid wire data or exchange failures.
    fn body(&self, owner: &FileBatch, input: Submission) -> Result<HttpRequest>;
    /// Decode original progress and file identifiers.
    ///
    /// # Errors
    /// Reports unsupported input, invalid wire data or exchange failures.
    fn snapshot(&self, bytes: &[u8]) -> Result<Snapshot>;
    /// Encode a single page selector.
    ///
    /// # Errors
    /// Reports unsupported input, invalid wire data or exchange failures.
    fn page_query(&self, after: Option<&str>, limit: u8) -> Result<Vec<(&'static str, String)>>;
    /// Decode a bounded page into snapshots and a native continuation cursor.
    ///
    /// # Errors
    /// Rejects an invalid page, job or cursor.
    fn page(
        &self,
        bytes: &[u8],
        after: Option<&str>,
        limit: u8,
    ) -> Result<(Vec<Snapshot>, Option<String>)>;
}
/// Model, namespace and transport for this batch port.
pub struct FileBatch {
    protocol: Box<dyn FileProtocol>,
    collection: String,
    model: ModelRef,
    profile: VendorProfile,
    scope: Option<String>,
    transport: Arc<dyn HttpTransport>,
}
impl FileBatch {
    /// Construct a port in an explicit host-configured namespace.
    ///
    /// # Errors
    ///
    /// Rejects a model from another provider.
    pub fn new(
        protocol: impl FileProtocol + 'static,
        model: ModelRef,
        profile: VendorProfile,
        scope: Option<String>,
        transport: Arc<dyn HttpTransport>,
    ) -> Result<Self> {
        if model.provider != profile.provider {
            return Err(Error::InvalidInput("batch model provider mismatch".into()));
        }
        profile.validate_quirks(|q| protocol.supports_quirk(q))?;
        let collection = profile
            .collection_route(crate::Endpoint::BatchJobs)?
            .to_owned();
        Ok(Self {
            protocol: Box::new(protocol),
            collection,
            model,
            profile,
            scope,
            transport,
        })
    }
    fn collection(&self) -> &str {
        &self.collection
    }
    /// Explicit rejection of a semantic operation not implemented by this wire.
    #[must_use]
    pub fn unavailable(&self) -> Error {
        Error::Unsupported {
            what: "file batch operation".into(),
            provider: self.profile.provider.clone(),
        }
    }
    /// Bound model identity.
    #[must_use]
    pub fn model(&self) -> &ModelRef {
        &self.model
    }
    /// Validate and return an administrative file ID for this credential namespace.
    ///
    /// # Errors
    /// Fails for foreign or malformed references.
    pub fn file(&self, f: &ProviderFileRef) -> Result<String> {
        f.validate_owner(&self.profile.provider, self.scope.as_deref())?;
        segment(&f.id)?;
        Ok(f.id.clone())
    }
    /// Encode a native submission only against this configured collection.
    ///
    /// # Errors
    /// Returns route or serialization errors.
    pub fn submission<T: serde::Serialize>(&self, body: &T) -> Result<HttpRequest> {
        HttpRequest::post_json(&self.profile, self.collection(), body)
    }
    async fn read(&self, r: HttpRequest) -> Result<Vec<u8>> {
        read_bounded(check_status(self.transport.send(r).await?).await?).await
    }
    async fn resource(&self, job: &JobRef, method: HttpMethod, suffix: &str) -> Result<BatchJob> {
        job.validate_owner(
            InferenceOperation::Batch,
            &self.profile.provider,
            self.scope.as_deref(),
        )?;
        segment(job.id())?;
        let req = HttpRequest::on(
            &self.profile,
            method,
            &format!("{}/{}{suffix}", self.collection(), job.id()),
        )?;
        let data = self.snapshot(self.protocol.snapshot(&self.read(req).await?)?)?;
        if data.reference != *job {
            return Err(Error::Codec("returned native batch id mismatch".into()));
        }
        Ok(data)
    }
}
/// Validate one resource path segment, never an absolute locator.
///
/// # Errors
/// Fails for invalid native resource identifiers.
pub fn segment(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 512
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(Error::InvalidInput(
            "invalid batch resource identifier".into(),
        ));
    }
    Ok(())
}
mod list;
mod snapshot;
#[async_trait::async_trait]
impl NativeBatch for FileBatch {
    type Input = Submission;
    async fn submit(&self, input: Self::Input) -> Result<BatchJob> {
        let request = self.protocol.body(self, input)?;
        self.snapshot(self.protocol.snapshot(&self.read(request).await?)?)
    }
}

#[async_trait::async_trait]
impl norte_core::batch::BatchControl for FileBatch {
    async fn retrieve(&self, job: &JobRef) -> Result<BatchJob> {
        self.resource(job, HttpMethod::Get, "").await
    }
    async fn cancel(&self, job: &JobRef) -> Result<BatchJob> {
        self.resource(job, HttpMethod::Post, "/cancel").await
    }
    async fn list(&self, after: Option<&str>, limit: u8) -> Result<BatchPage> {
        self.page(after, limit).await
    }
}
