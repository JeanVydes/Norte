//! The neutral reader must not turn wire-only data into a fabricated message.
use super::batch_results::{inline, messages_from, reference};
use norte::{
    Capabilities, FinishReason, MessageStatus, ModelRef, Result,
    batch::{ItemOutcome, ResultLimits},
    gemini::{GeminiGenerate, batch::GeminiBatch, presets::gemini_profile},
    http::WireAdapter,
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
    let model: ModelRef = "host/submission-alias".parse()?;
    let mut profile = gemini_profile("fixture")?;
    profile.provider = model.provider.clone();
    profile.base_url = server.base.parse().expect("loopback");
    let port = GeminiBatch::new(
        GeminiGenerate::new(model.clone(), profile, Capabilities::default())?,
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
    let model: ModelRef = "host/never-used-as-provenance".parse()?;
    let mut profile = gemini_profile("fixture")?;
    profile.provider = model.provider.clone();
    let wire = GeminiGenerate::new(model, profile, Capabilities::default())?;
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
