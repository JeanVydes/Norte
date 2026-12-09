//! Bedrock control-plane batch jobs. S3 input/output access is the caller's
//! responsibility. Never forward Bedrock credentials to an S3 URL.
//! Use `presets::bedrock_batch_profile_with` for the control-plane origin. `BatchSubmit`, `BatchJobs`, and `BatchList` are independent; Converse runtime profiles provide none of them.
mod dto;
mod results;
use norte_core::{
    Error, ModelRef, Result,
    batch::{BatchCounts, BatchJob, BatchPage, NativeBatch},
    operation::{InferenceOperation, JobPhase, JobRef},
};
use norte_http::{
    Endpoint, HttpMethod, HttpRequest, HttpTransport, VendorProfile,
    ported::{check_status, read_dto},
};
pub use results::{decode_record, decode_results};
use serde::Deserialize;

use std::sync::Arc;

/// Schema used by every record of the input JSONL.
#[derive(Clone, Copy, serde::Serialize)]
pub enum Invocation {
    /// Bedrock Converse input in `modelInput`.
    Converse,
    /// Model-native invocation body in `modelInput`.
    InvokeModel,
}

/// Explicit permissions and object-storage locations for one native submission.
pub struct BedrockBatchInput {
    /// Provider-scoped model or inference profile.
    pub model: ModelRef,
    /// Human-chosen job name.
    pub name: String,
    /// IAM role the provider may assume to access these S3 objects.
    pub role_arn: String,
    /// S3 URI of the prepared input manifest or prefix.
    pub input_s3: String,
    /// S3 URI where the provider writes its output files.
    pub output_s3: String,
    /// Contract of the records in the input file.
    pub invocation: Invocation,
    /// Optional caller-managed idempotency token (not automatically regenerated).
    pub client_token: Option<String>,
}

/// Control-plane profile for a region (not its bedrock-runtime inference endpoint).
pub struct BedrockBatch {
    profile: VendorProfile,
    transport: Arc<dyn HttpTransport>,
    scope: Option<String>,
}

fn s3(uri: &str) -> Result<&str> {
    let rest = uri
        .strip_prefix("s3://")
        .ok_or_else(|| Error::InvalidInput("expected s3:// location".into()))?;
    let bucket = rest.split('/').next().unwrap_or_default();
    if bucket.is_empty()
        || !bucket
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
        || uri.contains(['?', '#'])
        || uri.chars().any(char::is_control)
    {
        return Err(Error::InvalidInput("invalid S3 location".into()));
    }
    Ok(uri)
}
fn job_id(id: &str) -> Result<()> {
    // The API accepts a 12-character job id or its Bedrock ARN.
    let valid_id = |s: &str| s.len() == 12 && s.bytes().all(|b| b.is_ascii_alphanumeric());
    if valid_id(id) {
        return Ok(());
    }
    let mut arn = id.splitn(6, ':');
    let valid = arn.next() == Some("arn")
        && arn.next().is_some_and(|p| {
            p.starts_with("aws") && p.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        })
        && arn.next() == Some("bedrock")
        && arn.next().is_some_and(|r| {
            !r.is_empty() && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && arn
            .next()
            .is_some_and(|a| a.len() == 12 && a.bytes().all(|b| b.is_ascii_digit()))
        && arn
            .next()
            .and_then(|r| r.strip_prefix("model-invocation-job/"))
            .is_some_and(valid_id);
    if valid {
        Ok(())
    } else {
        Err(Error::InvalidInput(
            "invalid Bedrock batch job identifier".into(),
        ))
    }
}
impl BedrockBatch {
    /// Uses a host-configured control-plane profile with its normal `SigV4` authentication.
    #[must_use]
    pub fn new(
        profile: VendorProfile,
        transport: Arc<dyn HttpTransport>,
        scope: Option<String>,
    ) -> Self {
        Self {
            profile,
            transport,
            scope,
        }
    }
    fn resource(&self, reference: &JobRef, method: HttpMethod, stop: bool) -> Result<HttpRequest> {
        reference.validate_owner(
            InferenceOperation::Batch,
            &self.profile.provider,
            self.scope.as_deref(),
        )?;
        job_id(reference.id())?;
        let req = HttpRequest::on(
            &self.profile,
            method,
            self.profile.collection_route(Endpoint::BatchJobs)?,
        )?;
        let mut url = req.url().clone();
        {
            let mut seg = url
                .path_segments_mut()
                .map_err(|()| Error::InvalidInput("bad control-plane base".into()))?;
            seg.push(reference.id());
            if stop {
                seg.push("stop");
            }
        }
        req.with_url(url.as_str())
    }
    async fn read<T: serde::de::DeserializeOwned>(&self, req: HttpRequest) -> Result<T> {
        read_dto(check_status(self.transport.send(req).await?).await?).await
    }
    fn job(&self, s: Snapshot) -> Result<BatchJob> {
        job_id(&s.job_arn)?;
        let phase = s.status.as_deref().map(|s| match s {
            "Submitted" | "Validating" | "Scheduled" => JobPhase::Queued,
            "InProgress" => JobPhase::Running,
            "Completed" => JobPhase::Succeeded,
            "PartiallyCompleted" => JobPhase::PartiallySucceeded,
            "Failed" => JobPhase::Failed,
            "Stopping" => JobPhase::Cancelling,
            "Stopped" => JobPhase::Cancelled,
            "Expired" => JobPhase::Expired,
            other => JobPhase::Other(other.into()),
        });
        let storage_output = s.output_data_config.map(|o| o.s3_output_data_config.s3_uri);
        if let Some(uri) = &storage_output {
            s3(uri)?;
        }
        Ok(BatchJob {
            reference: JobRef::new(
                InferenceOperation::Batch,
                self.profile.provider.clone(),
                self.scope.clone(),
                s.job_arn,
            )?,
            phase,
            native_status: s.status,
            storage_output,
            counts: BatchCounts {
                total: s.total_record_count,
                succeeded: s.success_record_count,
                failed: s.error_record_count,
                ..Default::default()
            },
            output: None,
            errors: None,
        })
    }
}
#[async_trait::async_trait]
impl NativeBatch for BedrockBatch {
    type Input = BedrockBatchInput;
    async fn submit(&self, input: Self::Input) -> Result<BatchJob> {
        if input.model.provider != self.profile.provider
            || input.name.trim().is_empty()
            || input.role_arn.trim().is_empty()
        {
            return Err(Error::InvalidInput(
                "invalid batch config or mismatched Bedrock model".into(),
            ));
        }
        let body = dto::Submission {
            job_name: &input.name,
            model_id: input.model.model.as_str(),
            role_arn: &input.role_arn,
            model_invocation_type: input.invocation,
            client_request_token: input.client_token.as_deref(),
            input_data_config: dto::Input {
                s3_input_data_config: dto::Source {
                    s3_uri: s3(&input.input_s3)?,
                    s3_input_format: "JSONL",
                },
            },
            output_data_config: dto::Output {
                s3_output_data_config: dto::Target {
                    s3_uri: s3(&input.output_s3)?,
                },
            },
        };
        self.job(
            self.read(HttpRequest::post_json(
                &self.profile,
                &self
                    .profile
                    .endpoint_for(&input.model, Endpoint::BatchSubmit)?,
                &body,
            )?)
            .await?,
        )
    }
}

#[async_trait::async_trait]
impl norte_core::batch::BatchControl for BedrockBatch {
    async fn retrieve(&self, job: &JobRef) -> Result<BatchJob> {
        let result = self.job(
            self.read(self.resource(job, HttpMethod::Get, false)?)
                .await?,
        )?;
        if result.reference.id() != job.id()
            && result.reference.id().rsplit('/').next() != Some(job.id())
        {
            return Err(Error::Codec("Bedrock job identifier mismatch".into()));
        }
        Ok(result)
    }
    async fn cancel(&self, job: &JobRef) -> Result<BatchJob> {
        let response = self
            .transport
            .send(self.resource(job, HttpMethod::Post, true)?)
            .await?;
        norte_http::ported::read_bounded(check_status(response).await?).await?;
        Ok(BatchJob {
            reference: job.clone(),
            phase: None,
            native_status: None,
            counts: BatchCounts::default(),
            storage_output: None,
            output: None,
            errors: None,
        })
    }
    async fn list(&self, after: Option<&str>, limit: u8) -> Result<BatchPage> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page {
            invocation_job_summaries: Vec<Snapshot>,
            next_token: Option<String>,
        }
        if !(1..=100).contains(&limit) {
            return Err(Error::InvalidInput("page size must be 1..=100".into()));
        }
        let req = HttpRequest::on(
            &self.profile,
            HttpMethod::Get,
            self.profile.collection_route(Endpoint::BatchList)?,
        )?;
        let mut url = req.url().clone();
        url.query_pairs_mut()
            .append_pair("maxResults", &limit.to_string());
        if let Some(token) = after {
            url.query_pairs_mut().append_pair("nextToken", token);
        }
        let page: Page = self.read(req.with_url(url.as_str())?).await?;
        Ok(BatchPage {
            jobs: page
                .invocation_job_summaries
                .into_iter()
                .map(|v| self.job(v))
                .collect::<Result<_>>()?,
            next: page.next_token,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    job_arn: String,
    status: Option<String>,
    total_record_count: Option<u64>,
    success_record_count: Option<u64>,
    error_record_count: Option<u64>,
    output_data_config: Option<Output>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Output {
    s3_output_data_config: Location,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    s3_uri: String,
}
