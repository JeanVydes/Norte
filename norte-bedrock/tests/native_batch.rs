//! Bedrock control-plane jobs and runtime counts use distinct configured origins.
use norte_bedrock::{
    batch::{BedrockBatch, BedrockBatchInput, Invocation, decode_results},
    converse::BedrockConverse,
    presets,
};
use norte_core::batch::BatchControl as _;
use norte_core::{
    GenerationCapabilities, Message, ModelRef, ModelRequest, Result,
    batch::{ItemOutcome, NativeBatch},
    operation::JobPhase,
    token_count::TokenCounter,
};
use norte_http::{AuthScheme, ServiceBinding, VendorProfile};
use norte_testing::files_server::{Answer, Server};

#[tokio::test]
async fn batch_rejects_another_wire_before_http() -> Result<()> {
    let server = Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider("bedrock")
        .wire(norte_bedrock::WIRE_CONVERSE)
        .base_url(&server.base)
        .endpoint(norte_http::Endpoint::BatchJobs, "jobs")
        .endpoint(norte_http::Endpoint::BatchList, "jobs")
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    assert!(BedrockBatch::try_new(service.clone(), None).is_err());
    assert!(
        BedrockBatch::new(service, None)
            .list(None, 5)
            .await
            .is_err()
    );
    assert!(server.recorded().is_empty());
    Ok(())
}
#[tokio::test]
async fn batch_uses_control_plane_and_s3_while_count_uses_converse_input() -> Result<()> {
    let id = "arn:aws:bedrock:us-east-1:123456789012:model-invocation-job/abcdefghijkl";
    let ctrl = Server::start(vec![
        Answer::json(&format!(r#"{{"jobArn":"{id}"}}"#)),
        Answer::json(&format!(
            r#"{{"jobArn":"{id}","status":"PartiallyCompleted","successRecordCount":1,"errorRecordCount":1,"outputDataConfig":{{"s3OutputDataConfig":{{"s3Uri":"s3://bucket/out"}}}}}}"#
        )),
        Answer::json("{}"),
        Answer::json(r#"{"invocationJobSummaries":[],"nextToken":"more"}"#),
    ]);
    let runtime = Server::start(vec![Answer::json(r#"{"inputTokens":4}"#)]);
    let profile = VendorProfile::builder()
        .preset(presets::batch("us-east-1")?)
        .auth(AuthScheme::bearer("fixture"))
        .base_url(&ctrl.base)
        .endpoint(norte_http::Endpoint::BatchSubmit, "custom/submit")
        .endpoint(norte_http::Endpoint::BatchJobs, "custom/jobs")
        .endpoint(norte_http::Endpoint::BatchList, "custom/list")
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "test".parse()?);
    let batch = BedrockBatch::new(ServiceBinding::builder(profile).build()?, None);
    let job = batch
        .submit(BedrockBatchInput {
            model: model.clone(),
            name: "test".into(),
            role_arn: "arn:aws:iam::123456789012:role/batch".into(),
            input_s3: "s3://bucket/in".into(),
            output_s3: "s3://bucket/out".into(),
            invocation: Invocation::Converse,
            client_token: Some("caller-token".into()),
        })
        .await?;
    assert_eq!(job.phase, None);
    let snapshot = batch.retrieve(&job.reference).await?;
    assert_eq!(snapshot.phase, Some(JobPhase::PartiallySucceeded));
    assert_eq!(snapshot.counts.failed, Some(1));
    assert_eq!(snapshot.storage_output.as_deref(), Some("s3://bucket/out"));
    assert_eq!(batch.cancel(&job.reference).await?.phase, None);
    assert_eq!(batch.list(None, 5).await?.next.as_deref(), Some("more"));
    assert_eq!(
        ctrl.recorded.lock().expect("recorded")[3].path(),
        "/custom/list?maxResults=5"
    );
    let profile = VendorProfile::builder()
        .preset(presets::converse("us-east-1")?)
        .auth(AuthScheme::bearer("fixture"))
        .build()?;
    assert!(
        profile
            .collection_route(norte_http::Endpoint::BatchJobs)
            .is_err()
    );
    assert_eq!(
        ctrl.recorded.lock().expect("recorded")[0].path(),
        "/custom/submit"
    );
    let profile = profile.into_builder().base_url(&runtime.base).build()?;
    let converse = BedrockConverse::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_reference(model.clone())?,
        GenerationCapabilities::default(),
    )?;
    let req = ModelRequest::new(
        model,
        vec![Message::system("instructions"), Message::user("hello")],
    );
    assert_eq!(converse.count_input_tokens(&req).await?, 4);
    assert_eq!(runtime.one().path(), "/model/test/count-tokens");
    assert!(runtime.one().body_text().contains("\"converse\""));
    assert!(
        ctrl.recorded.lock().expect("recorded")[1]
            .path()
            .contains("%2Fabcdefghijkl")
    );
    let results = decode_results::<serde::de::IgnoredAny>(
        br#"{"recordId":"r1","error":{"errorCode":400,"errorMessage":"bad input"}}"#,
    )?;
    assert!(matches!(results[0].outcome, ItemOutcome::Failed { .. }));
    Ok(())
}
