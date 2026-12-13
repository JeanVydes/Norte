//! Scripted Messages batch requests, unordered item failures and native count.
use norte_anthropic::{batch::AnthropicBatch, messages::AnthropicMessages, presets::batch};
use norte_core::{
    GenerationCapabilities, GenerationSupport, Message, ModelRef, ModelRequest, Result,
    SupportedParam,
    batch::{BatchItem, ItemId, ItemOutcome, NativeBatch},
    operation::JobPhase,
    token_count::TokenCounter,
};
use norte_http::{AuthScheme, ServiceBinding, VendorProfile};
use norte_testing::files_server::{Answer, Server};

#[derive(serde::Deserialize)]
struct Create {
    requests: Vec<Row>,
}
#[derive(serde::Deserialize)]
struct Row {
    custom_id: String,
    params: Params,
}
#[derive(serde::Deserialize)]
struct Params {
    model: String,
    max_tokens: u64,
    stream: Option<bool>,
}
#[tokio::test]
async fn inline_messages_and_result_identity_survive_a_failed_item() -> Result<()> {
    let server=Server::start(vec![Answer::json(r#"{"id":"msgbatch_test","processing_status":"ended","request_counts":{"processing":0,"succeeded":0,"errored":1,"canceled":0,"expired":0}}"#),Answer::bytes(br#"{"custom_id":"item1","result":{"type":"errored","error":{"type":"error","error":{"type":"invalid_request_error","message":"invalid"}}}}"#),Answer::json(r#"{"input_tokens":11}"#)]);
    let profile = VendorProfile::builder()
        .preset(batch()?)
        .auth(AuthScheme::header("x-api-key", "fixture"))
        .base_url(&server.base)
        .endpoint(norte_http::Endpoint::CountTokens, "messages/count_tokens")
        .endpoint(norte_http::Endpoint::BatchJobs, "custom/requests")
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "fixture".parse()?);
    let messages = AnthropicMessages::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_reference(model.clone())?,
        GenerationCapabilities::builder()
            .generation(
                GenerationSupport::builder()
                    .supported(SupportedParam::MaxOutputTokens)
                    .build(),
            )
            .build()?,
    )?;
    let port = AnthropicBatch::new(messages.clone(), None);
    let mut req = ModelRequest::new(model, vec![Message::user("hello")]);
    req.params.max_output_tokens = Some(193);
    let tiny = AnthropicBatch::new(messages.clone(), None).with_byte_limit(48);
    assert!(matches!(
        tiny.submit(vec![BatchItem {
            id: ItemId::new("item1")?,
            request: req.clone()
        }])
        .await,
        Err(norte_core::Error::LimitExceeded { .. })
    ));
    assert!(server.recorded.lock().expect("recorder").is_empty());
    let job = port
        .submit(vec![BatchItem {
            id: ItemId::new("item1")?,
            request: req.clone(),
        }])
        .await?;
    assert_eq!(job.phase, Some(JobPhase::Succeeded));
    assert_eq!(job.counts.failed, Some(1));
    let result = port.results(&job.reference).await?;
    assert_eq!(result[0].id.as_str(), "item1");
    assert!(matches!(result[0].outcome, ItemOutcome::Failed { .. }));
    assert_eq!(messages.count_input_tokens(&req).await?, 11);
    let seen = server.recorded.lock().expect("recorded");
    assert_eq!(seen[0].path(), "/custom/requests");
    let create: Create = serde_json::from_slice(&seen[0].body)?;
    let [row] = create.requests.as_slice() else {
        panic!("expected one native row")
    };
    assert_eq!(row.custom_id, "item1");
    assert_eq!(row.params.model, "fixture");
    assert_eq!(row.params.max_tokens, 193);
    assert_eq!(row.params.stream, None);
    assert_eq!(seen[1].path(), "/custom/requests/msgbatch_test/results");
    assert_eq!(seen[2].path(), "/messages/count_tokens");
    Ok(())
}

#[tokio::test]
async fn completed_messages_share_replay_and_usage_across_buffered_and_streamed_results()
-> Result<()> {
    use futures_util::TryStreamExt;
    use norte_core::batch::ResultLimits;
    use norte_core::{CitationSource, FinishReason, MessageStatus, Part, Role};
    use norte_http::Endpoint;

    let line = include_str!("../fixtures/message-batch-success.jsonl").trim_end();
    let invalid = [
        line.replace(
            r#""model":"reported-revision""#,
            r#""model":"not a model id""#,
        ),
        line.replace(r#""text":"answer""#, r#""text":24"#),
        line.replace(r#""input_tokens":3"#, r#""input_tokens":"3""#),
    ];
    let server = Server::start(
        [line, line]
            .into_iter()
            .chain(invalid.iter().map(String::as_str))
            .map(|v| Answer::bytes(v.as_bytes()))
            .collect(),
    );
    let profile = VendorProfile::builder()
        .preset(batch()?)
        .auth(AuthScheme::header("x-api-key", "fixture"))
        .base_url(&server.base)
        .endpoint(Endpoint::BatchJobs, "custom/jobs")
        .build()?;
    let reference = ModelRef::new(profile.provider().clone(), "host-model".parse()?);
    let adapter = AnthropicMessages::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_reference(reference.clone())?,
        GenerationCapabilities::default(),
    )?;
    let port = AnthropicBatch::new(adapter, None);
    let job = norte_core::operation::JobRef::new(
        norte_core::operation::InferenceOperation::Batch,
        reference.provider.clone(),
        None,
        "job",
    )?;
    for results in [
        port.results(&job).await?,
        port.results_stream(&job, ResultLimits::default())
            .await?
            .try_collect()
            .await?,
    ] {
        let [item] = results.as_slice() else {
            panic!("one row")
        };
        assert_eq!(item.id.as_str(), "completed");
        let ItemOutcome::Succeeded(result) = &item.outcome else {
            panic!("expected normalized message")
        };
        let message = &result.message;
        assert_eq!(result.id, "msg_complete");
        assert_eq!(message.role, Role::Assistant);
        let origin = message.origin.as_ref().expect("provenance");
        assert_eq!(origin.model.provider, reference.provider);
        assert_eq!(origin.model.model.as_str(), "reported-revision");
        assert_eq!(origin.finish_reason, FinishReason::Length);
        assert_eq!(origin.status, MessageStatus::Truncated);
        assert_eq!(origin.usage.input_tokens, Some(6));
        assert_eq!(origin.usage.output_tokens, Some(4));
        assert_eq!(origin.usage.reasoning_tokens, Some(2));
        assert_eq!(origin.usage.vendor["other_dimension"], 9);
        let [
            Part::Text(text),
            Part::ToolCall(call),
            Part::Reasoning(reason),
            Part::Extension(ext),
        ] = message.parts.as_slice()
        else {
            panic!("expected ordered typed parts")
        };
        assert_eq!(
            text.citations[0].source,
            CitationSource::Range { start: 2, end: 6 }
        );
        assert_eq!(call.arguments["key"], 42);
        let expected_scope = norte_core::ContinuityScope::Exact(origin.model.clone());
        assert_eq!(
            call.continuity.as_ref().expect("native tool binding").scope,
            expected_scope
        );
        assert_eq!(
            reason.continuity.as_ref().expect("native signature").scope,
            expected_scope
        );
        assert_eq!(ext.data["type"], "future_block");
    }
    for _ in invalid {
        assert!(port.results(&job).await.is_err());
    }
    Ok(())
}
