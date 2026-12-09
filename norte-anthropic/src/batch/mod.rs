//! Anthropic's native Message Batches. Each item uses the normal Messages
//! request codec; a given port is bound to one model's declared capabilities.
//! Set the profile’s `BatchJobs` collection for submit, list, retrieval, cancellation, and results. Job IDs are validated before constructing a child resource.

mod delivery;
mod submit;
use crate::messages::{AnthropicMessages, MessageOutput, NativeMessage};
use futures_util::TryStreamExt;
use norte_core::{
    Error, Result,
    batch::{
        BatchCounts, BatchItem, BatchJob, BatchPage, ItemId, ItemOutcome, ItemResult, NativeBatch,
        ResultLimits, ResultStream, decode_jsonl, stream_jsonl,
    },
    operation::{InferenceOperation, JobPhase, JobRef},
};
use norte_http::{
    Endpoint, HttpMethod, HttpRequest, WireAdapter,
    ported::{check_status, read_bounded, read_dto},
};
use serde::Deserialize;

/// Model-bound batch adapter sharing the Messages port's configured transport.
pub struct AnthropicBatch {
    model: AnthropicMessages,
    scope: Option<String>,
    byte_limit: usize,
}
impl AnthropicBatch {
    /// Bind the configured model and opaque account namespace.
    #[must_use]
    pub fn new(model: AnthropicMessages, scope: Option<String>) -> Self {
        Self {
            model,
            scope,
            byte_limit: 256_000_000,
        }
    }
    /// Set a tighter local cap on the complete request and on each host-side item.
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
        validate_id(job.id(), 512)?;
        Ok(format!(
            "{}/{}",
            self.model.profile().collection_route(Endpoint::BatchJobs)?,
            job.id()
        ))
    }
    fn job(&self, s: Snapshot) -> Result<BatchJob> {
        validate_id(&s.id, 512)?;
        let c = s.request_counts;
        let total = [c.processing, c.succeeded, c.errored, c.canceled, c.expired]
            .into_iter()
            .try_fold(0_u64, u64::checked_add)
            .ok_or_else(|| Error::Codec("batch counts overflow".into()))?;
        let phase = match s.processing_status.as_str() {
            "in_progress" => JobPhase::Running,
            "canceling" => JobPhase::Cancelling,
            "ended" => JobPhase::Succeeded,
            other => JobPhase::Other(other.into()),
        };
        Ok(BatchJob {
            reference: JobRef::new(
                InferenceOperation::Batch,
                self.model.profile().provider.clone(),
                self.scope.clone(),
                s.id,
            )?,
            phase: Some(phase),
            native_status: Some(s.processing_status),
            storage_output: None,
            counts: BatchCounts {
                total: Some(total),
                succeeded: Some(c.succeeded),
                failed: Some(c.errored),
                cancelled: Some(c.canceled),
                expired: Some(c.expired),
            },
            output: None,
            errors: None,
        })
    }
    async fn send<T: serde::de::DeserializeOwned>(&self, request: HttpRequest) -> Result<T> {
        read_dto(check_status(self.model.transport().send(request).await?).await?).await
    }
    async fn known(&self, job: &JobRef, method: HttpMethod, suffix: &str) -> Result<BatchJob> {
        let snapshot = self.job(
            self.send(HttpRequest::on(
                self.model.profile(),
                method,
                &format!("{}{suffix}", self.path(job)?),
            )?)
            .await?,
        )?;
        if &snapshot.reference != job {
            return Err(Error::Codec("batch response identifier mismatch".into()));
        }
        Ok(snapshot)
    }
    /// Reads the native JSONL results through the configured origin, never
    /// through a response-supplied URL. For large files, prefer the streaming variant.
    ///
    /// # Errors
    ///
    /// Returns an error on invalid ownership, provider failure or malformed results.
    pub async fn results(&self, job: &JobRef) -> Result<Vec<ItemResult<MessageOutput>>> {
        let response = self.result_response(job).await?;
        decode_jsonl(&read_bounded(response).await?, |line| {
            normalize(decode_result(line)?, &self.model)
        })
    }

    /// Streams results without buffering the entire download.
    ///
    /// # Errors
    ///
    /// Rejects invalid job ownership or a failed HTTP response. Record errors
    /// and resource limit violations are yielded by the resulting stream.
    pub async fn results_stream(
        &self,
        job: &JobRef,
        limits: ResultLimits,
    ) -> Result<ResultStream<MessageOutput>> {
        let model = self.model.clone();
        Ok(Box::pin(
            stream_jsonl(self.result_response(job).await?.body, limits, decode_result)
                .and_then(move |item| std::future::ready(normalize(item, &model))),
        ))
    }

    async fn result_response(&self, job: &JobRef) -> Result<norte_http::HttpResponse> {
        let path = format!("{}/results", self.path(job)?);
        check_status(
            self.model
                .transport()
                .send(HttpRequest::on(
                    self.model.profile(),
                    HttpMethod::Get,
                    &path,
                )?)
                .await?,
        )
        .await
    }
}

fn validate_id(id: &str, limit: usize) -> Result<()> {
    if id.is_empty()
        || id.len() > limit
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        Err(Error::InvalidInput(
            "invalid Anthropic batch identifier".into(),
        ))
    } else {
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Outcome {
    Succeeded { message: Box<NativeMessage> },
    Errored { error: ApiError },
    Canceled,
    Expired,
}
#[derive(Deserialize)]
struct ApiError {
    error: Diagnostic,
}
#[derive(Deserialize)]
struct Diagnostic {
    #[serde(rename = "type")]
    code: String,
    message: String,
}
fn decode_result(line: &[u8]) -> Result<ItemResult<NativeMessage>> {
    #[derive(Deserialize)]
    struct Line {
        custom_id: String,
        result: Outcome,
    }
    let item: Line = serde_json::from_slice(line)?;
    let outcome = match item.result {
        Outcome::Succeeded { message } => ItemOutcome::Succeeded(*message),
        Outcome::Errored { error } => ItemOutcome::Failed {
            code: error.error.code,
            message: error.error.message,
        },
        Outcome::Canceled => ItemOutcome::Cancelled,
        Outcome::Expired => ItemOutcome::Expired,
    };
    Ok(ItemResult {
        id: ItemId::new(item.custom_id)?,
        outcome,
    })
}
fn normalize(
    item: ItemResult<NativeMessage>,
    model: &AnthropicMessages,
) -> Result<ItemResult<MessageOutput>> {
    let outcome = match item.outcome {
        ItemOutcome::Succeeded(native) => ItemOutcome::Succeeded(native.normalize(model)?),
        ItemOutcome::Failed { code, message } => ItemOutcome::Failed { code, message },
        ItemOutcome::Cancelled => ItemOutcome::Cancelled,
        ItemOutcome::Expired => ItemOutcome::Expired,
    };
    Ok(ItemResult {
        id: item.id,
        outcome,
    })
}

#[async_trait::async_trait]
impl NativeBatch for AnthropicBatch {
    type Input = Vec<BatchItem>;
    async fn submit(&self, input: Self::Input) -> Result<BatchJob> {
        self.submit_bounded(input).await
    }
    async fn retrieve(&self, job: &JobRef) -> Result<BatchJob> {
        self.known(job, HttpMethod::Get, "").await
    }
    async fn cancel(&self, job: &JobRef) -> Result<BatchJob> {
        self.known(job, HttpMethod::Post, "/cancel").await
    }
    async fn list(&self, after: Option<&str>, limit: u8) -> Result<BatchPage> {
        #[derive(Deserialize)]
        struct Page {
            data: Vec<Snapshot>,
            has_more: bool,
            last_id: Option<String>,
        }
        if !(1..=100).contains(&limit) {
            return Err(Error::InvalidInput("page size must be 1..=100".into()));
        }
        let request = HttpRequest::on(
            self.model.profile(),
            HttpMethod::Get,
            self.model.profile().collection_route(Endpoint::BatchJobs)?,
        )?;
        let mut url = request.url().clone();
        url.query_pairs_mut()
            .append_pair("limit", &limit.to_string());
        if let Some(id) = after {
            validate_id(id, 512)?;
            url.query_pairs_mut().append_pair("after_id", id);
        }
        let page: Page = self.send(request.with_url(url.as_str())?).await?;
        let next = if page.has_more {
            let id = page
                .last_id
                .ok_or_else(|| Error::Codec("missing batch cursor".into()))?;
            validate_id(&id, 512)?;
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
}

#[derive(Deserialize)]
struct Counts {
    processing: u64,
    succeeded: u64,
    errored: u64,
    canceled: u64,
    expired: u64,
}
#[derive(Deserialize)]
struct Snapshot {
    id: String,
    processing_status: String,
    request_counts: Counts,
}
