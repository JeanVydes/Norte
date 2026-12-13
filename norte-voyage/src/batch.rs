//! Single-file batches using a cursor and per-job request parameters.
use norte_core::batch::{FileOperation, Submission};
use norte_core::{Error, Result, batch::BatchCounts, operation::JobPhase};
use norte_http::HttpRequest;
use norte_http::ported::file_jobs::{FileBatch, FileProtocol, Snapshot};
use serde::Deserialize;
#[derive(Default, Deserialize)]
struct Counts {
    total: Option<u64>,
    completed: Option<u64>,
    failed: Option<u64>,
}
#[derive(Deserialize)]
struct Voyage {
    id: String,
    status: String,
    request_counts: Option<Counts>,
    output_file_id: Option<String>,
    error_file_id: Option<String>,
}

#[derive(serde::Serialize)]
struct Params<'a> {
    model: &'a str,
}
#[derive(serde::Serialize)]
struct CreateJob<'a> {
    request_params: Params<'a>,
    completion_window: &'a str,
    endpoint: &'a str,
    input_file_id: String,
}

/// Native file-backed job wire.
pub struct Batches;
impl FileProtocol for Batches {
    fn supports_wire_family(&self, family: &norte_core::WireFamily) -> bool {
        family.matches_any(&[crate::WIRE_BATCH])
    }
    fn body(&self, owner: &FileBatch, input: Submission) -> Result<HttpRequest> {
        let [file] = input.files.as_slice() else {
            return Err(Error::InvalidInput("expected a single batch file".into()));
        };
        let endpoint = match input.operation {
            FileOperation::Embeddings => "/v1/embeddings",
            FileOperation::ContextualizedEmbeddings => "/v1/contextualizedembeddings",
            FileOperation::Rerank => "/v1/rerank",
            _ => return Err(owner.unavailable()),
        };
        owner.submission(&CreateJob {
            request_params: Params {
                model: owner.model().model.as_str(),
            },
            completion_window: "12h",
            endpoint,
            input_file_id: owner.file(file)?,
        })
    }
    fn snapshot(&self, bytes: &[u8]) -> Result<Snapshot> {
        Ok(snapshot(serde_json::from_slice(bytes)?))
    }
    fn page_query(&self, after: Option<&str>, limit: u8) -> Result<Vec<(&'static str, String)>> {
        let mut pairs = vec![("limit", limit.to_string())];
        if let Some(id) = after {
            norte_http::ported::file_jobs::segment(id)?;
            pairs.push(("after", id.into()));
        }
        Ok(pairs)
    }
    fn page(
        &self,
        bytes: &[u8],
        _: Option<&str>,
        limit: u8,
    ) -> Result<(Vec<Snapshot>, Option<String>)> {
        #[derive(Deserialize)]
        struct Page {
            data: Vec<Voyage>,
            has_more: Option<bool>,
            last_id: Option<String>,
        }
        let Page {
            data,
            has_more,
            last_id,
        } = serde_json::from_slice(bytes)?;
        let rows = data.into_iter().map(snapshot).collect::<Vec<_>>();
        let next = if has_more.unwrap_or(rows.len() == usize::from(limit)) {
            let id = last_id
                .or_else(|| rows.last().map(|r| r.id.clone()))
                .ok_or_else(|| Error::Codec("missing cursor".into()))?;
            norte_http::ported::file_jobs::segment(&id)?;
            Some(id)
        } else {
            None
        };
        Ok((rows, next))
    }
}

mod records;
pub use records::decode_record;

fn snapshot(v: Voyage) -> Snapshot {
    let phase = match v.status.as_str() {
        "validating" => JobPhase::Queued,
        "in_progress" | "finalizing" | "partial_finalizing" => JobPhase::Running,
        "completed" => JobPhase::Succeeded,
        "partially_completed" => JobPhase::PartiallySucceeded,
        "failed" => JobPhase::Failed,
        "cancelling" | "canceling" => JobPhase::Cancelling,
        "cancelled" | "canceled" => JobPhase::Cancelled,
        _ => JobPhase::Other(v.status.clone()),
    };
    let c = v.request_counts.unwrap_or_default();
    Snapshot {
        id: v.id,
        status: v.status,
        phase,
        counts: BatchCounts {
            total: c.total,
            succeeded: c.completed,
            failed: c.failed,
            ..BatchCounts::default()
        },
        output: v.output_file_id,
        errors: v.error_file_id,
    }
}
