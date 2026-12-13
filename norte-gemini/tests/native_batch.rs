//! Native long-running batch and structured Gemini count on a local fixture.
use norte_core::batch::BatchControl as _;
use norte_core::{
    GenerationCapabilities, Message, ModelRef, ModelRequest, Result,
    batch::{BatchItem, ItemId, ItemOutcome, NativeBatch},
    operation::JobPhase,
    token_count::TokenCounter,
};
use norte_gemini::{
    batch::{GeminiBatch, GeminiBatchInput, GeminiSubmission},
    generate::GeminiGenerate,
    presets,
};
use norte_http::{AuthScheme, ServiceBinding, VendorProfile};
use norte_testing::files_server::{Answer, Server};
#[tokio::test]
async fn long_running_batch_and_full_request_count() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(r#"{"name":"batches/abc","metadata":{"state":"BATCH_STATE_PENDING"}}"#),
        Answer::json(
            r#"{"name":"batches/abc","done":true,"metadata":{"state":"BATCH_STATE_SUCCEEDED"},"response":{"inlinedResponses":{"inlinedResponses":[{"metadata":{"key":"row"},"response":{"candidates":[]}}]}}}"#,
        ),
        Answer::json("{}"),
        Answer::json(r#"{"totalTokens":3}"#),
        Answer::json(r#"{"operations":[],"nextPageToken":"next"}"#),
    ]);
    let profile = VendorProfile::builder()
        .preset(presets::batch()?)
        .auth(AuthScheme::header("x-goog-api-key", "fixture"))
        .base_url(&server.base)
        .endpoint(
            norte_http::Endpoint::CountTokens,
            "models/{model}:countTokens",
        )
        .endpoint(norte_http::Endpoint::BatchSubmit, "alt/{model}:submit")
        .endpoint(norte_http::Endpoint::BatchJobs, "alt/jobs")
        .endpoint(norte_http::Endpoint::BatchList, "alt/list")
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "gemini-fixture".parse()?);
    let service = ServiceBinding::builder(profile).build()?;
    let generate = GeminiGenerate::new(
        service.bind_reference(model.clone())?,
        GenerationCapabilities::default(),
    )?;
    let port = GeminiBatch::new(generate.clone(), None);
    let req = ModelRequest::new(
        model,
        vec![Message::system("rules"), Message::user("hello")],
    );
    let tiny = GeminiBatch::new(generate.clone(), None).with_byte_limit(64);
    assert!(matches!(
        tiny.submit(GeminiSubmission {
            display_name: "small".into(),
            input: GeminiBatchInput::Inline(vec![BatchItem {
                id: ItemId::new("row")?,
                request: req.clone()
            }])
        })
        .await,
        Err(norte_core::Error::LimitExceeded { .. })
    ));
    assert!(server.recorded.lock().expect("recorder").is_empty());
    let job = port
        .submit(GeminiSubmission {
            display_name: "example".into(),
            input: GeminiBatchInput::Inline(vec![BatchItem {
                id: ItemId::new("row")?,
                request: req.clone(),
            }]),
        })
        .await?;
    assert_eq!(job.phase, Some(JobPhase::Queued));
    assert!(matches!(
        port.inline_results(&job.reference).await?.expect("results")[0].outcome,
        ItemOutcome::Succeeded(_)
    ));
    assert_eq!(port.cancel(&job.reference).await?.phase, None);
    assert_eq!(generate.count_input_tokens(&req).await?, 3);
    assert_eq!(port.list(None, 4).await?.next.as_deref(), Some("next"));
    let seen = server.recorded.lock().expect("recorded");
    assert_eq!(seen[0].path(), "/alt/gemini-fixture:submit");
    let submission: serde_json::Value = serde_json::from_slice(&seen[0].body)?;
    assert_eq!(submission["batch"]["displayName"], "example");
    assert_eq!(submission["batch"]["model"], "models/gemini-fixture");
    assert_eq!(seen[2].path(), "/alt/jobs/abc:cancel");
    assert_eq!(seen[4].path(), "/alt/list?pageSize=4");
    let body: serde_json::Value = serde_json::from_slice(&seen[3].body)?;
    assert_eq!(
        body["generateContentRequest"]["systemInstruction"]["parts"][0]["text"],
        "rules"
    );
    assert_eq!(
        body["generateContentRequest"]["model"],
        "models/gemini-fixture"
    );
    Ok(())
}
