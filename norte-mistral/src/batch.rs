//! Multi-file jobs with independently numbered list pages.
use norte_core::batch::{FileOperation, Submission};
use norte_core::{Error, Result, batch::BatchCounts, operation::JobPhase};
use norte_http::HttpRequest;
use norte_http::ported::file_jobs::{FileBatch, FileProtocol, Snapshot};
use serde::Deserialize;
#[derive(Deserialize)]
struct Mistral {
    id: String,
    status: String,
    succeeded_requests: Option<u64>,
    failed_requests: Option<u64>,
    total_requests: Option<u64>,
    output_file: Option<String>,
    error_file: Option<String>,
}

#[derive(serde::Serialize)]
struct CreateJob<'a> {
    model: &'a str,
    endpoint: &'a str,
    input_files: Vec<String>,
}

/// Native file-backed job wire.
pub struct Jobs;
fn number(after: Option<&str>, limit: u8) -> Result<u64> {
    let Some(cursor) = after else { return Ok(0) };
    let (n, size) = cursor
        .split_once(':')
        .ok_or_else(|| Error::InvalidInput("invalid batch page cursor".into()))?;
    if size != limit.to_string() {
        return Err(Error::InvalidInput("page size changed".into()));
    }
    n.parse()
        .map_err(|_| Error::InvalidInput("invalid batch page number".into()))
}
impl FileProtocol for Jobs {
    fn supports_wire_family(&self, family: &norte_core::WireFamily) -> bool {
        family.matches_any(&[crate::WIRE_BATCH])
    }
    fn body(&self, owner: &FileBatch, input: Submission) -> Result<HttpRequest> {
        if input.files.is_empty() || input.files.len() > 1000 {
            return Err(Error::InvalidInput(
                "expected 1..=1000 files per job".into(),
            ));
        }
        let files = input
            .files
            .iter()
            .map(|f| owner.file(f))
            .collect::<Result<Vec<_>>>()?;
        let endpoint = match input.operation {
            FileOperation::Chat => "/v1/chat/completions",
            FileOperation::Embeddings => "/v1/embeddings",
            FileOperation::Moderations => "/v1/moderations",
            _ => return Err(owner.unavailable()),
        };
        owner.submission(&CreateJob {
            model: owner.model().model.as_str(),
            endpoint,
            input_files: files,
        })
    }
    fn snapshot(&self, bytes: &[u8]) -> Result<Snapshot> {
        Ok(snapshot(serde_json::from_slice(bytes)?))
    }
    fn page_query(&self, after: Option<&str>, limit: u8) -> Result<Vec<(&'static str, String)>> {
        Ok(vec![
            ("page", number(after, limit)?.to_string()),
            ("page_size", limit.to_string()),
        ])
    }
    fn page(
        &self,
        bytes: &[u8],
        after: Option<&str>,
        limit: u8,
    ) -> Result<(Vec<Snapshot>, Option<String>)> {
        #[derive(Deserialize)]
        struct Page {
            data: Vec<Mistral>,
            total: u64,
        }
        let Page { data, total } = serde_json::from_slice(bytes)?;
        let rows = data.into_iter().map(snapshot).collect::<Vec<_>>();
        let next = number(after, limit)?
            .checked_add(1)
            .ok_or_else(|| Error::InvalidInput("page overflow".into()))?;
        Ok((
            rows,
            (next.saturating_mul(limit.into()) < total).then(|| format!("{next}:{limit}")),
        ))
    }
}

mod records;
pub use records::decode_record;

fn snapshot(m: Mistral) -> Snapshot {
    let phase = match m.status.as_str() {
        "QUEUED" => JobPhase::Queued,
        "RUNNING" => JobPhase::Running,
        "SUCCESS" => JobPhase::Succeeded,
        "FAILED" => JobPhase::Failed,
        "TIMEOUT_EXCEEDED" => JobPhase::Expired,
        "CANCELLATION_REQUESTED" => JobPhase::Cancelling,
        "CANCELLED" => JobPhase::Cancelled,
        _ => JobPhase::Other(m.status.clone()),
    };
    Snapshot {
        id: m.id,
        status: m.status,
        phase,
        counts: BatchCounts {
            total: m.total_requests,
            succeeded: m.succeeded_requests,
            failed: m.failed_requests,
            ..BatchCounts::default()
        },
        output: m.output_file,
        errors: m.error_file,
    }
}
