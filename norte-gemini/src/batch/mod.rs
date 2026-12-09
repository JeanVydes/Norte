//! Gemini Developer API batch operations (not Vertex AI jobs).
//! Configure `BatchSubmit` for model-scoped submission, `BatchJobs` for lookup and cancellation, and `BatchList` for pagination. Returned resource names identify jobs; they never supply an authenticated URL.
mod dto;
mod results;
use crate::generate::output::Generated;
use dto::Operation;
mod submit;
use crate::generate::GeminiGenerate;
use norte_core::{
    Error, ProviderFileRef, Result,
    batch::{BatchCounts, BatchItem, BatchJob, BatchPage, ItemId, ItemResult, NativeBatch},
    operation::{InferenceOperation, JobPhase, JobRef},
};
use norte_http::{
    Endpoint, HttpMethod, HttpRequest, WireAdapter,
    ported::{check_status, read_dto},
};
pub use results::decode_record;

use std::collections::BTreeSet;

/// Input union supported by `models.batchGenerateContent`.
pub enum GeminiBatchInput {
    /// Inline generation calls correlated using each item's metadata key.
    Inline(Vec<BatchItem>),
    /// JSONL file uploaded to the same Gemini Files namespace.
    File(ProviderFileRef),
}

/// Named submission to the Gemini Developer API.
pub struct GeminiSubmission {
    /// Nonempty human-readable label for the job.
    pub display_name: String,
    /// Exactly one source of generation requests.
    pub input: GeminiBatchInput,
}

/// A batch port backed by the configured Gemini generation codec.
pub struct GeminiBatch {
    model: GeminiGenerate,
    scope: Option<String>,
    byte_limit: usize,
}

fn resource<'a>(value: &'a str, collection: &str) -> Result<&'a str> {
    let Some((prefix, id)) = value.split_once('/') else {
        return Err(Error::InvalidInput("invalid Gemini resource name".into()));
    };
    if prefix != collection
        || id.is_empty()
        || id.len() > 512
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        || matches!(id, "." | "..")
    {
        return Err(Error::InvalidInput(
            "invalid Gemini resource segment".into(),
        ));
    }
    Ok(value)
}

impl GeminiBatch {
    /// Bind a model, transport and nonsecret account scope.
    #[must_use]
    pub fn new(model: GeminiGenerate, scope: Option<String>) -> Self {
        Self {
            model,
            scope,
            byte_limit: 20_000_000,
        }
    }
    /// Apply a tighter host cap to every submitted wire body and individual input.
    #[must_use]
    pub fn with_byte_limit(mut self, bytes: usize) -> Self {
        self.byte_limit = self.byte_limit.min(bytes);
        self
    }
    fn path(&self, job: &JobRef) -> Result<String> {
        job.validate_owner(
            InferenceOperation::Batch,
            &self.model.profile().provider,
            self.scope.as_deref(),
        )?;
        resource(job.id(), "batches")?;
        let (_, id) = job
            .id()
            .split_once('/')
            .ok_or_else(|| Error::InvalidInput("invalid batch resource".into()))?;
        Ok(format!(
            "{}/{id}",
            self.model.profile().collection_route(Endpoint::BatchJobs)?
        ))
    }
    async fn read<T: serde::de::DeserializeOwned>(&self, r: HttpRequest) -> Result<T> {
        read_dto(check_status(self.model.transport().send(r).await?).await?).await
    }
    async fn operation(&self, job: &JobRef) -> Result<Operation> {
        let value: Operation = self
            .read(HttpRequest::on(
                self.model.profile(),
                HttpMethod::Get,
                &self.path(job)?,
            )?)
            .await?;
        if value.name != job.id() {
            return Err(Error::Codec(
                "operation response identifier mismatch".into(),
            ));
        }
        Ok(value)
    }
    fn job(&self, v: &Operation) -> Result<BatchJob> {
        let name = v.name.as_str();
        resource(name, "batches")?;
        let status = v.metadata.as_ref().and_then(|m| m.state.as_deref());
        let phase = status.map(|s| match s {
            "BATCH_STATE_PENDING" | "JOB_STATE_PENDING" | "JOB_STATE_QUEUED" => JobPhase::Queued,
            "BATCH_STATE_RUNNING" | "JOB_STATE_RUNNING" => JobPhase::Running,
            "BATCH_STATE_SUCCEEDED" | "JOB_STATE_SUCCEEDED" => JobPhase::Succeeded,
            "BATCH_STATE_FAILED" | "JOB_STATE_FAILED" => JobPhase::Failed,
            "BATCH_STATE_CANCELLED" | "JOB_STATE_CANCELLED" => JobPhase::Cancelled,
            "JOB_STATE_CANCELLING" => JobPhase::Cancelling,
            "BATCH_STATE_EXPIRED" | "JOB_STATE_EXPIRED" => JobPhase::Expired,
            other => JobPhase::Other(other.into()),
        });
        let stats = v.metadata.as_ref().and_then(|m| m.batch_stats.as_ref());
        let output = v
            .response
            .as_ref()
            .and_then(|r| r.responses_file.as_deref())
            .map(|id| -> Result<_> {
                resource(id, "files")?;
                let mut file = ProviderFileRef::new(self.model.profile().provider.clone(), id);
                file.scope.clone_from(&self.scope);
                Ok(file)
            })
            .transpose()?;
        let phase = match (phase, v.error.as_ref()) {
            (Some(p @ (JobPhase::Cancelled | JobPhase::Expired)), _) => Some(p),
            (_, Some(error)) if error.code == Some(1) => Some(JobPhase::Cancelled),
            (_, Some(_)) => Some(JobPhase::Failed),
            (phase, None) => phase,
        };
        Ok(BatchJob {
            reference: JobRef::new(
                InferenceOperation::Batch,
                self.model.profile().provider.clone(),
                self.scope.clone(),
                name,
            )?,
            phase,
            native_status: status.map(str::to_owned),
            counts: BatchCounts {
                total: stats
                    .and_then(|s| s.request_count.as_ref())
                    .map(dto::Count::value)
                    .transpose()?,
                succeeded: stats
                    .and_then(|s| s.successful_request_count.as_ref())
                    .map(dto::Count::value)
                    .transpose()?,
                failed: stats
                    .and_then(|s| s.failed_request_count.as_ref())
                    .map(dto::Count::value)
                    .transpose()?,
                ..Default::default()
            },
            output,
            errors: None,
            storage_output: None,
        })
    }
    /// Retrieves correlated results for an inline batch. A pending or file-backed
    /// job has no inline results; a completed, empty inline array is distinct.
    ///
    /// # Errors
    ///
    /// Rejects malformed records or duplicate IDs; does not treat a failed item as success.
    pub async fn inline_results(&self, job: &JobRef) -> Result<Option<Vec<ItemResult<Generated>>>> {
        let operation = self.operation(job).await?;
        let Some(items) = operation.response.and_then(|r| r.inlined_responses) else {
            return Ok(None);
        };
        let mut seen = BTreeSet::new();
        items
            .inlined_responses
            .into_iter()
            .map(|row| {
                let id = ItemId::new(row.metadata.key)?;
                if !seen.insert(id.clone()) {
                    return Err(Error::Codec("duplicate batch result id".into()));
                }
                let outcome = row.outcome.decode()?;
                Ok(ItemResult { id, outcome })
            })
            .collect::<Result<Vec<_>>>()
            .map(Some)
    }
}

#[async_trait::async_trait]
impl NativeBatch for GeminiBatch {
    type Input = GeminiSubmission;
    async fn submit(&self, input: Self::Input) -> Result<BatchJob> {
        self.submit_bounded(input).await
    }
    async fn retrieve(&self, job: &JobRef) -> Result<BatchJob> {
        self.job(&self.operation(job).await?)
    }
    async fn cancel(&self, job: &JobRef) -> Result<BatchJob> {
        let path = format!("{}:cancel", self.path(job)?);
        #[derive(serde::Serialize)]
        struct Empty {}
        let response = self
            .model
            .transport()
            .send(HttpRequest::post_json(
                self.model.profile(),
                &path,
                &Empty {},
            )?)
            .await?;
        norte_http::ported::read_bounded(check_status(response).await?).await?;
        Ok(BatchJob {
            reference: job.clone(),
            phase: None,
            native_status: None,
            counts: BatchCounts::default(),
            output: None,
            errors: None,
            storage_output: None,
        })
    }
    async fn list(&self, after: Option<&str>, limit: u8) -> Result<BatchPage> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            #[serde(default)]
            operations: Vec<Operation>,
            next_page_token: Option<String>,
        }
        if limit == 0 {
            return Err(Error::InvalidInput("zero batch page size".into()));
        }
        let request = HttpRequest::on(
            self.model.profile(),
            HttpMethod::Get,
            self.model.profile().collection_route(Endpoint::BatchList)?,
        )?;
        let mut url = request.url().clone();
        url.query_pairs_mut()
            .append_pair("pageSize", &limit.to_string());
        if let Some(cursor) = after {
            url.query_pairs_mut().append_pair("pageToken", cursor);
        }
        let page: Page = self.read(request.with_url(url.as_str())?).await?;
        Ok(BatchPage {
            jobs: page
                .operations
                .iter()
                .map(|v| self.job(v))
                .collect::<Result<_>>()?,
            next: page.next_page_token.filter(|s| !s.is_empty()),
        })
    }
}
