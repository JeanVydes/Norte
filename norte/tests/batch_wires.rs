//! Local-only fixtures for otherwise distinct provider job endpoints.
use norte::batch::BatchControl as _;
use norte::batch::{FileOperation, Submission};
use norte::http::ported::file_jobs::FileBatch;
use norte::http::{ServiceBinding, VendorProfile};
use norte::testing::files_server::{Answer, Server};
use norte::{ModelRef, ProviderFileRef, Result, batch::NativeBatch, operation::JobPhase};

#[test]
fn file_batch_protocols_reject_foreign_wire_families() -> Result<()> {
    let server = Server::start(vec![]);
    let model = ModelRef::new("fixture".parse()?, "example".parse()?);
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire(norte::voyage::WIRE_BATCH)
        .base_url(&server.base)
        .endpoint(norte::http::Endpoint::BatchJobs, "batches")
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model)?;
    assert!(FileBatch::new(norte::mistral::batch::Jobs, binding.clone(), None).is_err());
    assert!(FileBatch::new(norte::voyage::batch::Batches, binding, None).is_ok());
    assert!(server.recorded().is_empty());
    Ok(())
}
#[tokio::test]
async fn native_file_jobs_keep_protocol_scope_and_pagination() -> Result<()> {
    for numbered in [true, false] {
        let (raw, list, path) = if numbered {
            (
                r#"{"id":"job-1","status":"CANCELLATION_REQUESTED","succeeded_requests":2,"output_file":"file-1"}"#,
                r#"{"data":[],"total":0}"#,
                "/batch/jobs",
            )
        } else {
            (
                r#"{"id":"job-1","status":"cancelling","request_counts":{"completed":2},"output_file_id":"file-1"}"#,
                r#"{"data":[],"has_more":false}"#,
                "/batches",
            )
        };
        let server = Server::start(vec![
            Answer::json(raw),
            Answer::json(raw),
            Answer::json(raw),
            Answer::json(list),
        ]);
        let model = ModelRef::new("fixture".parse()?, "example".parse()?);
        let profile = VendorProfile::builder()
            .provider(model.provider.clone())
            .wire(if numbered {
                norte::mistral::WIRE_BATCH
            } else {
                norte::voyage::WIRE_BATCH
            })
            .base_url(&server.base)
            .endpoint(
                norte::http::Endpoint::BatchJobs,
                path.trim_start_matches('/'),
            )
            .build()?;
        let f = ProviderFileRef::new(model.provider.clone(), "input");
        let service = ServiceBinding::builder(profile)
            .build()?
            .bind_reference(model.clone())?;
        let port = if numbered {
            FileBatch::new(norte::mistral::batch::Jobs, service, Some("blue".into()))?
        } else {
            FileBatch::new(norte::voyage::batch::Batches, service, Some("blue".into()))?
        };
        let submission = |file| Submission {
            operation: if numbered {
                FileOperation::Chat
            } else {
                FileOperation::Rerank
            },
            files: vec![file],
        };
        assert!(port.submit(submission(f.clone())).await.is_err());
        let job = port.submit(submission(f.with_scope("blue"))).await?;
        assert_eq!(job.counts.succeeded, Some(2));
        assert_eq!(job.output.expect("file").scope.as_deref(), Some("blue"));
        assert_eq!(
            port.retrieve(&job.reference).await?.reference,
            job.reference
        );
        assert_eq!(
            port.cancel(&job.reference).await?.phase,
            Some(JobPhase::Cancelling)
        );
        assert!(port.list(None, 10).await?.next.is_none());
        let seen = server.recorded.lock().expect("fixture");
        assert_eq!(seen.len(), 4);
        assert_eq!(seen[0].path(), path);
        let body: serde_json::Value = serde_json::from_slice(&seen[0].body)?;
        if numbered {
            assert_eq!(body["input_files"][0], "input");
            assert_eq!(body["endpoint"], "/v1/chat/completions");
        } else {
            assert_eq!(body["request_params"]["model"], "example");
            assert_eq!(body["completion_window"], "12h");
        }
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct Body {
    usage: Usage,
}

#[derive(serde::Deserialize)]
struct Usage {
    total_tokens: u64,
}

type Decoder = fn(&[u8]) -> Result<norte::batch::ItemResult<Body>>;
const MISTRAL: Decoder = norte::mistral::batch::decode_record;
const VOYAGE: Decoder = norte::voyage::batch::decode_record;

#[test]
fn both_native_files_require_and_decode_the_requested_result_type() -> Result<()> {
    use norte::batch::ItemOutcome;
    for decode in [MISTRAL, VOYAGE] {
        let item = decode(br#"{"custom_id":"y","response":{"status_code":200,"body":{"usage":{"total_tokens":3}}},"error":null}"#)?;
        assert_eq!(item.id.as_str(), "y");
        assert!(
            matches!(item.outcome, ItemOutcome::Succeeded(result) if result.usage.total_tokens == 3)
        );
        for invalid in [
            r#"{"custom_id":"y","response":{}}"#,
            r#"{"custom_id":"y","response":{"status_code":200}}"#,
            r#"{"custom_id":"y","response":{"status_code":200,"body":null}}"#,
            r#"{"custom_id":"y","response":{"status_code":200,"body":{"usage":23}}}"#,
            r#"{"custom_id":"y","response":{"status_code":700}}"#,
            r#"{"custom_id":"y","response":{"status_code":200,"body":{"usage":{"total_tokens":3}}},"error":{"code":"x","message":"ambiguous"}}"#,
            r#"{"custom_id":"y","response":{"request_id":"req","unwrapped":{"usage":{"total_tokens":3}}}}"#,
        ] {
            assert!(decode(invalid.as_bytes()).is_err(), "accepted {invalid}");
        }
    }
    Ok(())
}

#[test]
fn distinguish_native_response_failures_from_job_level_row_errors() -> Result<()> {
    use norte::batch::ItemOutcome;
    for (decode, row, expected_code, expected_message) in [
        (
            VOYAGE,
            r#"{"custom_id":"x","response":{"status_code":500,"message":"upstream unavailable"},"error":null}"#,
            "500",
            "upstream unavailable",
        ),
        (
            VOYAGE,
            r#"{"custom_id":"x","response":null,"error":{"code":"batch_expired","message":"unfinished"}}"#,
            "batch_expired",
            "unfinished",
        ),
        (
            MISTRAL,
            r#"{"custom_id":"x","response":{"status_code":429,"body":{"object":"error","code":"1300","message":"rate limited"}}}"#,
            "1300",
            "rate limited",
        ),
        (
            MISTRAL,
            r#"{"custom_id":"x","response":{"status_code":422,"body":{"error":{"message":"invalid input"}}}}"#,
            "422",
            "invalid input",
        ),
        (
            MISTRAL,
            r#"{"custom_id":"x","response":null,"error":{"code":"job_error","message":"unfinished"}}"#,
            "job_error",
            "unfinished",
        ),
    ] {
        let record = decode(row.as_bytes())?;
        assert_eq!(record.id.as_str(), "x");
        assert!(
            matches!(record.outcome, ItemOutcome::Failed { code, message } if code == expected_code && message == expected_message)
        );
    }
    Ok(())
}
