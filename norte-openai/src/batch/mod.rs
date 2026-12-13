//! `OpenAI` native file-backed batches. Upload the input JSONL with Files purpose
//! `batch`; read output and error references using the same scoped Files port.
//! The host declares the administrative collection with `Endpoint::BatchJobs`. The per-row API selector remains a field of the native manifest, not a transport destination.
mod manifest;
pub use manifest::{
    chat_manifest, chat_manifest_with_limit, embeddings_manifest, embeddings_manifest_with_limit,
    moderation_manifest, moderation_manifest_with_limit, responses_manifest,
    responses_manifest_with_limit,
};
mod results;
use norte_core::{
    Error, ProviderFileRef, Result,
    batch::{BatchCounts, BatchJob, BatchPage, NativeBatch},
    operation::{InferenceOperation, JobPhase, JobRef},
};
use norte_http::{
    Endpoint, HttpMethod, HttpRequest, ServiceBinding,
    ported::{check_status, read_dto},
};
pub use results::{decode_record, decode_results};
use serde::Deserialize;

/// Native endpoints accepted in an `OpenAI` batch manifest.
#[derive(Clone, Copy, Debug)]
pub enum BatchEndpoint {
    /// Responses API.
    Responses,
    /// Chat Completions.
    Chat,
    /// Embeddings.
    Embeddings,
    /// Text classification through the Moderations API.
    Moderations,
}

impl BatchEndpoint {
    fn path(self) -> &'static str {
        match self {
            Self::Responses => crate::endpoints::RESPONSES.batch_selector,
            Self::Chat => crate::endpoints::CHAT.batch_selector,
            Self::Embeddings => crate::endpoints::EMBEDDINGS.batch_selector,
            Self::Moderations => crate::endpoints::MODERATIONS.batch_selector,
        }
    }
}

/// A JSONL file previously uploaded to the same provider account.
pub struct BatchInput {
    /// Provider-owned administrative file reference (not a URL).
    pub file: ProviderFileRef,
    /// All lines in the file must address this endpoint.
    pub endpoint: BatchEndpoint,
}

/// `OpenAI` asynchronous batch API, bound to one file and job namespace.
pub struct OpenAiBatch {
    service: ServiceBinding,
    scope: Option<String>,
}

impl OpenAiBatch {
    /// Binds the control-plane profile, transport and nonsecret account namespace.
    /// Defers profile validation until the first operation for source compatibility.
    /// Prefer [`Self::try_new`] when the host wants construction to fail early.
    #[must_use]
    pub fn new(service: ServiceBinding, scope: Option<String>) -> Self {
        Self { service, scope }
    }
    /// Binds an `OpenAI` batch control surface and checks its wire and route eagerly.
    ///
    /// # Errors
    /// Rejects a profile with another wire family or no batch jobs collection.
    pub fn try_new(service: ServiceBinding, scope: Option<String>) -> Result<Self> {
        service
            .profile()
            .validate_wire_family(&[crate::WIRE_BATCH])?;
        service.profile().collection_route(Endpoint::BatchJobs)?;
        Ok(Self { service, scope })
    }
    fn validate_wire(&self) -> Result<()> {
        self.service
            .profile()
            .validate_wire_family(&[crate::WIRE_BATCH])
    }
    fn resource(&self, job: &JobRef) -> Result<String> {
        self.validate_wire()?;
        job.validate_owner(
            InferenceOperation::Batch,
            self.service.profile().provider(),
            self.scope.as_deref(),
        )?;
        validate_id(job.id())?;
        Ok(format!(
            "{}/{}",
            self.service
                .profile()
                .collection_route(Endpoint::BatchJobs)?,
            job.id()
        ))
    }
    async fn read<T: serde::de::DeserializeOwned>(&self, request: HttpRequest) -> Result<T> {
        read_dto(check_status(self.service.transport().send(request).await?).await?).await
    }
    fn job(&self, raw: Snapshot) -> Result<BatchJob> {
        validate_id(&raw.id)?;
        let phase = match raw.status.as_str() {
            "validating" => JobPhase::Queued,
            "in_progress" | "finalizing" => JobPhase::Running,
            "cancelling" => JobPhase::Cancelling,
            "completed" => JobPhase::Succeeded,
            "failed" => JobPhase::Failed,
            "expired" => JobPhase::Expired,
            "cancelled" => JobPhase::Cancelled,
            other => JobPhase::Other(other.to_owned()),
        };
        let file = |id: String| -> Result<ProviderFileRef> {
            validate_id(&id)?;
            let mut file = ProviderFileRef::new(self.service.profile().provider().clone(), id);
            file.scope.clone_from(&self.scope);
            Ok(file)
        };
        let counts = raw.request_counts.unwrap_or_default();
        Ok(BatchJob {
            reference: JobRef::new(
                InferenceOperation::Batch,
                self.service.profile().provider().clone(),
                self.scope.clone(),
                raw.id,
            )?,
            phase: Some(phase),
            native_status: Some(raw.status),
            storage_output: None,
            counts: BatchCounts {
                total: counts.total,
                succeeded: counts.completed,
                failed: counts.failed,
                ..Default::default()
            },
            output: raw.output_file_id.map(file).transpose()?,
            errors: raw.error_file_id.map(file).transpose()?,
        })
    }
    async fn known(&self, request: HttpRequest, job: &JobRef) -> Result<BatchJob> {
        let snapshot = self.job(self.read(request).await?)?;
        if &snapshot.reference != job {
            return Err(Error::Codec("batch response identifier mismatch".into()));
        }
        Ok(snapshot)
    }
}

#[derive(serde::Serialize)]
struct Submit<'a> {
    input_file_id: &'a str,
    endpoint: &'a str,
    completion_window: &'a str,
}

#[derive(Deserialize)]
struct Snapshot {
    id: String,
    status: String,
    request_counts: Option<Counts>,
    output_file_id: Option<String>,
    error_file_id: Option<String>,
}
#[derive(Deserialize, Default)]
struct Counts {
    total: Option<u64>,
    completed: Option<u64>,
    failed: Option<u64>,
}

fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 512
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(Error::InvalidInput(
            "invalid OpenAI batch or file identifier".into(),
        ));
    }
    Ok(())
}

#[async_trait::async_trait]
impl NativeBatch for OpenAiBatch {
    type Input = BatchInput;
    async fn submit(&self, input: BatchInput) -> Result<BatchJob> {
        self.validate_wire()?;
        input
            .file
            .validate_owner(self.service.profile().provider(), self.scope.as_deref())?;
        validate_id(&input.file.id)?;
        let body = Submit {
            input_file_id: &input.file.id,
            endpoint: input.endpoint.path(),
            completion_window: "24h",
        };
        self.job(
            self.read(HttpRequest::post_json(
                self.service.profile(),
                self.service
                    .profile()
                    .collection_route(Endpoint::BatchJobs)?,
                &body,
            )?)
            .await?,
        )
    }
}

#[async_trait::async_trait]
impl norte_core::batch::BatchControl for OpenAiBatch {
    async fn retrieve(&self, job: &JobRef) -> Result<BatchJob> {
        self.known(
            HttpRequest::on(
                self.service.profile(),
                HttpMethod::Get,
                &self.resource(job)?,
            )?,
            job,
        )
        .await
    }
    async fn list(&self, after: Option<&str>, limit: u8) -> Result<BatchPage> {
        #[derive(Deserialize)]
        struct Page {
            data: Vec<Snapshot>,
            has_more: bool,
            last_id: Option<String>,
        }
        self.validate_wire()?;
        if !(1..=100).contains(&limit) {
            return Err(Error::InvalidInput(
                "batch page limit must be 1..=100".into(),
            ));
        }
        let mut request = HttpRequest::on(
            self.service.profile(),
            HttpMethod::Get,
            self.service
                .profile()
                .collection_route(Endpoint::BatchJobs)?,
        )?;
        let mut url = request.url().clone();
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string());
        if let Some(id) = after {
            validate_id(id)?;
            url.query_pairs_mut().append_pair("after", id);
        }
        request = request.with_url(url.as_str())?;
        let page: Page = self.read(request).await?;
        let next = if page.has_more {
            let id = page
                .last_id
                .ok_or_else(|| Error::Codec("missing batch cursor".into()))?;
            validate_id(&id)?;
            Some(id)
        } else {
            None
        };
        Ok(BatchPage {
            jobs: page
                .data
                .into_iter()
                .map(|v| self.job(v))
                .collect::<Result<_>>()?,
            next,
        })
    }
    async fn cancel(&self, job: &JobRef) -> Result<BatchJob> {
        let path = format!("{}/cancel", self.resource(job)?);
        self.known(
            HttpRequest::on(self.service.profile(), HttpMethod::Post, &path)?,
            job,
        )
        .await
    }
}
