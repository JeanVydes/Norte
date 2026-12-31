//! The neutral reader must not turn wire-only data into a fabricated message.
use super::batch_results::{inline, messages_from, reference};
use super::preset_profile;
use norte::{
    FinishReason, GenerationCapabilities, MessageStatus, ModelRef, Reasoning, Result,
    batch::{ItemOutcome, ResultLimits},
    gemini::{GeminiGenerate, batch::GeminiBatch, presets as gemini_presets},
    http::GenerationWire,
    testing::files_server::Server,
};
fn row(response: &str) -> String {
    format!(r#"{{"metadata":{{"key":"r"}},"response":{response}}}"#)
}

#[tokio::test]
async fn neutral_generation_is_truthful_and_native_candidates_remain_available() -> Result<()> {
    const MANY: &str = r#"{"modelVersion":"rev","responseId":"answer","usageMetadata":{"candidatesTokenCount":17},"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"a"}]},"finishReason":"STOP"},{"index":1,"content":{"role":"model","parts":[{"text":"b"}]},"finishReason":"STOP"}]}"#;
    let invalid = [
        MANY,
        r#"{"candidates":[{"finishReason":"STOP"}]}"#,
        r#"{"modelVersion":"bad identity","candidates":[{"finishReason":"STOP"}]}"#,
        r#"{"modelVersion":"rev","candidates":[{"content":{"parts":[{"text":"incomplete"}]}}]}"#,
        r#"{"modelVersion":"rev","candidates":[{"content":{"role":"user","parts":[]},"finishReason":"STOP"}]}"#,
        r#"{"modelVersion":"rev","promptFeedback":{"blockReason":"SAFETY"},"candidates":[{"finishReason":"STOP"}]}"#,
        r#"{"modelVersion":"rev","candidates":[]}"#,
    ];
    let mut replies = invalid.iter().map(|v| inline(&row(v))).collect::<Vec<_>>();
    replies.push(inline(&row(MANY)));
    replies.push(inline(&row(
        r#"{"modelVersion":"reported","promptFeedback":{"blockReason":"SAFETY"}}"#,
    )));
    let server = Server::start(replies);
    let model: ModelRef = ModelRef::new("host".parse()?, "submission-alias".parse()?);
    let profile = preset_profile(
        gemini_presets::batch()?,
        &model,
        &server.base,
        norte::http::AuthScheme::header("x-goog-api-key", "fixture"),
    )?;
    let port = GeminiBatch::new(
        GeminiGenerate::new(
            norte::http::ServiceBinding::builder(profile)
                .build()?
                .bind_reference(model.clone())?,
            GenerationCapabilities::default(),
        )?,
        Some("space".into()),
    );
    let job = reference(&model, "batches/1")?;
    for specimen in invalid {
        assert!(
            messages_from(&port, job.clone(), ResultLimits::default())
                .await
                .is_err(),
            "unexpected neutral success for {specimen}"
        );
    }
    let raw = port
        .inline_results(&job)
        .await?
        .expect("inline")
        .pop()
        .expect("one row");
    let ItemOutcome::Succeeded(native) = raw.outcome else {
        panic!("expected candidates")
    };
    assert_eq!(
        native
            .candidates
            .iter()
            .map(|c| c.index)
            .collect::<Vec<_>>(),
        [Some(0), Some(1)]
    );
    assert_eq!(native.response_id.as_deref(), Some("answer"));
    assert_eq!(
        native
            .usage_metadata
            .expect("one response-wide usage")
            .into_usage(None)?
            .output_tokens,
        Some(17)
    );
    let rows = messages_from(&port, job, ResultLimits::default())
        .await?
        .expect("blocked row");
    let ItemOutcome::Succeeded(message) = &rows[0].outcome else {
        panic!("expected prompt-block result")
    };
    let origin = message.origin.as_ref().expect("bound origin");
    assert_eq!(origin.model.model.as_str(), "reported");
    assert_eq!(origin.finish_reason, FinishReason::ContentFilter);
    assert_eq!(origin.status, MessageStatus::Complete);
    assert_eq!(message.parts, [] as [norte::Part; 0]);
    assert_eq!(
        origin.usage.output_tokens, None,
        "missing usage is not zero"
    );
    Ok(())
}

#[tokio::test]
async fn authorized_gemini_file_projection_uses_exactly_the_job_normalizer() -> Result<()> {
    use futures_util::{StreamExt as _, stream};
    use norte::batch::{BatchDelivery, BatchResults, JsonlResults};
    let model: ModelRef = ModelRef::new("host".parse()?, "never-used-as-provenance".parse()?);
    let profile = norte::http::VendorProfile::builder()
        .preset(gemini_presets::generate_content()?)
        .auth(norte::http::AuthScheme::header("x-goog-api-key", "fixture"))
        .provider(model.provider.clone())
        .build()?;
    let wire = GeminiGenerate::new(
        norte::http::ServiceBinding::builder(profile)
            .build()?
            .bind_reference(model)?,
        GenerationCapabilities::default(),
    )?;
    // Bytes from a host-owned download. No remote fetch is implied by this reader.
    let raw=br#"{"key":"a","response":{"modelVersion":"resolved","candidates":[{"content":{"parts":[{"text":"a"}]},"finishReason":"STOP"}]}}
{"key":"b","response":{"modelVersion":"resolved","candidates":[{"index":0},{"index":1}],"usageMetadata":{"candidatesTokenCount":91}}}
{"key":"c","error":{"code":8,"message":"quota"}}"#;
    let delivery = JsonlResults::new(norte::gemini::batch::decode_record)
        .open_results(
            Box::pin(stream::once(async { Ok(raw.as_slice().into()) })),
            ResultLimits::default(),
        )
        .await?
        .try_map(move |native| wire.completed_message(native));
    let BatchDelivery::Items(mut items) = delivery else {
        panic!("a file contains rows")
    };
    let first = items.next().await.expect("row")?;
    assert!(
        matches!(first.outcome,ItemOutcome::Succeeded(m) if m.text()=="a" && m.origin.as_ref().is_some_and(|o|o.model.model.as_str()=="resolved"))
    );
    assert!(matches!(
        items.next().await.expect("second"),
        Err(norte::Error::InvalidInput(_))
    ));
    assert!(
        matches!(items.next().await.expect("third")?.outcome,ItemOutcome::Failed{code,..} if code=="8")
    );
    assert!(items.next().await.is_none());
    Ok(())
}

#[tokio::test]
async fn reported_batch_signatures_survive_only_in_the_exact_followup_wire() -> Result<()> {
    use norte::{Message, ModelRequest};
    let alias: ModelRef = ModelRef::new("host".parse()?, "batch-reader".parse()?);
    let reported: ModelRef = ModelRef::new("host".parse()?, "actual-revision".parse()?);
    let native = r#"{"modelVersion":"actual-revision","candidates":[{"content":{"role":"model","parts":[{"thought":true,"text":"fixture summary","thoughtSignature":"fixture-summary"},{"functionCall":{"id":"fixture-id","name":"weather","args":{"city":"test"}},"thoughtSignature":"fixture-call"}]},"finishReason":"STOP"}]}"#;
    let server = Server::start(vec![inline(&row(native))]);
    let profile = preset_profile(
        gemini_presets::batch()?,
        &alias,
        &server.base,
        norte::http::AuthScheme::header("x-goog-api-key", "fixture"),
    )?;
    let job = GeminiBatch::new(
        GeminiGenerate::new(
            norte::http::ServiceBinding::builder(profile)
                .build()?
                .bind_reference(alias.clone())?,
            GenerationCapabilities::default(),
        )?,
        Some("space".into()),
    );
    let mut rows = messages_from(
        &job,
        reference(&alias, "batches/1")?,
        ResultLimits::default(),
    )
    .await?
    .expect("inline");
    let ItemOutcome::Succeeded(message) = rows.remove(0).outcome else {
        panic!("expected message")
    };
    assert_eq!(message.origin.as_ref().expect("origin").model, reported);
    assert_eq!(message.parts.len(), 2);
    assert!(message.parts.iter().all(|p| p.continuity().is_some()));
    let next = |target: &ModelRef, answer: Message| -> Result<_> {
        let profile = norte::http::VendorProfile::builder()
            .preset(gemini_presets::generate_content()?)
            .auth(norte::http::AuthScheme::header("x-goog-api-key", "fixture"))
            .provider(target.provider.clone())
            .build()?;
        let adapter = GeminiGenerate::new(
            norte::http::ServiceBinding::builder(profile)
                .build()?
                .bind_reference(target.clone())?,
            GenerationCapabilities::builder()
                .reasoning(Reasoning::builder().supported(true).build()?)
                .build()?,
        )?;
        adapter.request_body(&ModelRequest::new(
            target.clone(),
            vec![Message::user("before"), answer],
        ))
    };
    let body = next(&reported, message.clone())?;
    let parts = &body["contents"][1]["parts"];
    assert_eq!(parts[0]["thoughtSignature"], "fixture-summary");
    assert_eq!(parts[1]["thoughtSignature"], "fixture-call");
    assert_eq!(parts[1]["functionCall"]["id"], "fixture-id");
    for foreign in [
        alias,
        ModelRef::new("other".parse()?, "actual-revision".parse()?),
    ] {
        assert!(next(&foreign, message.clone()).is_err());
    }
    let mut altered = message;
    let norte::Part::Reasoning(thought) = &mut altered.parts[0] else {
        panic!("expected thought")
    };
    thought.continuity.as_mut().expect("token").family = "other.wire".parse()?;
    assert!(next(&reported, altered).is_err());
    Ok(())
}
