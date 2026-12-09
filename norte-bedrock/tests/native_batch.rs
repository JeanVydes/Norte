//! Bedrock control-plane jobs and runtime counts use distinct configured origins.
use norte_bedrock::{
    batch::{BedrockBatch, BedrockBatchInput, Invocation, decode_results},
    converse::BedrockConverse,
    presets::{bedrock_batch_profile_with, bedrock_converse_profile_with},
};
use norte_core::batch::BatchControl as _;
use norte_core::{
    Capabilities, Message, ModelRef, ModelRequest, Result,
    batch::{ItemOutcome, NativeBatch},
    operation::JobPhase,
    token_count::TokenCounter,
};
use norte_http::{AuthScheme, HttpClient, WireAdapter};
use norte_testing::files_server::{Answer, Server};
use std::sync::Arc;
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
    let mut profile = bedrock_batch_profile_with("us-east-1", AuthScheme::bearer("fixture"))?
        .with_endpoint(norte_http::Endpoint::BatchSubmit, "custom/submit")
        .with_endpoint(norte_http::Endpoint::BatchJobs, "custom/jobs")
        .with_endpoint(norte_http::Endpoint::BatchList, "custom/list");
    profile.base_url = ctrl.base.parse().expect("loopback");
    let model = ModelRef::new(profile.provider.clone(), "test".parse()?);
    let batch = BedrockBatch::new(profile, Arc::new(HttpClient::new()?), None);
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
    let mut profile = bedrock_converse_profile_with("us-east-1", AuthScheme::bearer("fixture"))?;
    assert!(
        profile
            .collection_route(norte_http::Endpoint::BatchJobs)
            .is_err()
    );
    assert_eq!(
        ctrl.recorded.lock().expect("recorded")[0].path(),
        "/custom/submit"
    );
    profile.base_url = runtime.base.parse().expect("loopback");
    let converse = BedrockConverse::new(model.clone(), profile, Capabilities::default())?;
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
