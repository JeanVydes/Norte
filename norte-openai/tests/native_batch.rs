//! Recorded native batch and input-count contracts: no provider credentials or traffic.
use norte_core::batch::BatchControl as _;
use norte_core::{
    GenerationCapabilities, Message, ModelRef, ModelRequest, ProviderFileRef, Result,
    batch::{ItemOutcome, NativeBatch},
    operation::{InferenceOperation, JobPhase, JobRef},
    token_count::TokenCounter,
};
use norte_http::{AuthScheme, ServiceBinding, VendorProfile};
use norte_openai::{
    batch::{BatchEndpoint, BatchInput, OpenAiBatch, decode_results},
    presets,
    responses::OpenAiResponses,
};
use norte_testing::files_server::{Answer, Server};

#[tokio::test]
async fn batch_rejects_another_wire_before_http() -> Result<()> {
    let server = Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(norte_openai::WIRE_CHAT)
        .base_url(&server.base)
        .endpoint(norte_http::Endpoint::BatchJobs, "batches")
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    assert!(OpenAiBatch::try_new(service.clone(), None).is_err());
    assert!(OpenAiBatch::new(service, None).list(None, 5).await.is_err());
    assert!(server.recorded().is_empty());
    Ok(())
}

#[derive(serde::Deserialize)]
struct Response {
    output: Vec<serde::de::IgnoredAny>,
}

#[tokio::test]
async fn file_batch_uses_scoped_files_and_correlated_results() -> Result<()> {
    let raw = r#"{"id":"batch_1","status":"completed","request_counts":{"total":2,"completed":1,"failed":1},"output_file_id":"file-ok","error_file_id":"file-bad"}"#;
    let server = Server::start(vec![
        Answer::json(raw),
        Answer::json(&format!(
            r#"{{"data":[{raw}],"has_more":true,"last_id":"batch_1"}}"#
        )),
        Answer::json(raw),
        Answer::json(r#"{"id":"batch_1","status":"cancelling"}"#),
    ]);
    let profile = VendorProfile::builder()
        .preset(presets::batch()?)
        .auth(AuthScheme::bearer("fixture"))
        .base_url(&server.base)
        .endpoint(norte_http::Endpoint::BatchJobs, "custom/jobs")
        .build()?;
    let provider = profile.provider().clone();
    let port = OpenAiBatch::new(
        ServiceBinding::builder(profile).build()?,
        Some("scope".into()),
    );
    let file = ProviderFileRef::new(provider.clone(), "file-in");
    assert!(
        port.submit(BatchInput {
            file: file.clone(),
            endpoint: BatchEndpoint::Responses
        })
        .await
        .is_err()
    );
    let job = port
        .submit(BatchInput {
            file: file.with_scope("scope"),
            endpoint: BatchEndpoint::Responses,
        })
        .await?;
    assert_eq!(job.phase, Some(JobPhase::Succeeded));
    assert_eq!(job.counts.failed, Some(1));
    assert_eq!(
        job.errors.expect("error file").scope.as_deref(),
        Some("scope")
    );
    assert_eq!(port.list(None, 5).await?.next.as_deref(), Some("batch_1"));
    assert_eq!(
        port.retrieve(&job.reference).await?.counts.succeeded,
        Some(1)
    );
    assert_eq!(
        port.cancel(&job.reference).await?.phase,
        Some(JobPhase::Cancelling)
    );
    assert!(
        port.retrieve(&JobRef::new(
            InferenceOperation::Batch,
            provider,
            Some("other".into()),
            "batch_1"
        )?)
        .await
        .is_err()
    );
    let seen = server.recorded.lock().expect("recorder");
    assert_eq!(seen.len(), 4);
    assert_eq!(seen[0].path(), "/custom/jobs");
    assert_eq!(seen[1].path(), "/custom/jobs?limit=5");
    assert_eq!(seen[3].path(), "/custom/jobs/batch_1/cancel");
    let rows=decode_results::<Response>(br#"{"custom_id":"two","response":null,"error":{"code":"batch_expired","message":"expired"}}
{"custom_id":"one","response":{"status_code":200,"body":{"output":[]}},"error":null}"#)?;
    assert_eq!(rows[0].id.as_str(), "two");
    assert!(matches!(rows[0].outcome, ItemOutcome::Failed { .. }));
    assert!(matches!(&rows[1].outcome, ItemOutcome::Succeeded(r) if r.output.is_empty()));
    Ok(())
}

#[tokio::test]
async fn input_count_is_native_and_zero_is_not_missing() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(r#"{"input_tokens":0}"#),
        Answer::json("{}"),
    ]);
    let profile = VendorProfile::builder()
        .preset(presets::responses()?)
        .auth(AuthScheme::bearer("fixture"))
        .base_url(&server.base)
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "test".parse()?);
    let service = ServiceBinding::builder(profile).build()?;
    let port = OpenAiResponses::new(
        service.bind_reference(model.clone())?,
        GenerationCapabilities::default(),
    )?;
    let req = ModelRequest::new(
        model,
        vec![Message::system("rules"), Message::user("hello")],
    );
    assert!(matches!(
        norte_openai::batch::responses_manifest_with_limit(
            &port,
            vec![norte_core::batch::BatchItem {
                id: norte_core::batch::ItemId::new("item1")?,
                request: req.clone()
            }],
            32
        ),
        Err(norte_core::Error::LimitExceeded { .. })
    ));
    let manifest = norte_openai::batch::responses_manifest(
        &port,
        vec![norte_core::batch::BatchItem {
            id: norte_core::batch::ItemId::new("item1")?,
            request: req.clone(),
        }],
    )?;
    let line: serde_json::Value = serde_json::from_slice(&manifest)?;
    assert_eq!(line["custom_id"], "item1");
    assert_eq!(line["url"], "/v1/responses");
    assert!(line["body"].get("stream").is_none());
    assert_eq!(port.count_input_tokens(&req).await?, 0);
    assert!(port.count_input_tokens(&req).await.is_err());
    let seen = server.recorded.lock().expect("recorded");
    assert_eq!(seen[0].path(), "/responses/input_tokens");
    assert!(seen[0].body_text().contains("rules"));
    assert!(!seen[0].body_text().contains("\"stream\""));
    Ok(())
}

#[test]
fn result_status_must_be_valid_before_classifying_an_item() -> Result<()> {
    for status in [99, 600, 700] {
        let line =
            format!(r#"{{"custom_id":"a","response":{{"status_code":{status},"body":{{}}}}}}"#);
        assert!(matches!(
            norte_openai::batch::decode_record::<String>(line.as_bytes()),
            Err(norte_core::Error::Codec(_))
        ));
    }
    let failed = norte_openai::batch::decode_record::<String>(br#"{"custom_id":"a","response":{"status_code":429,"body":{"error":{"message":"rate limited"}}}}"#)?;
    assert!(
        matches!(failed.outcome, ItemOutcome::Failed {code,message} if code=="429" && message=="rate limited")
    );
    Ok(())
}
