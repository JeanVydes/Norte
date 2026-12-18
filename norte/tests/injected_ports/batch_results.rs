//! One application-side consumer for native streams, inline jobs, and authorized file bodies.
use super::preset_profile;
use futures_util::TryStreamExt;
use norte::{
    Error, GenerationCapabilities, Message, ModelRef, ProviderFileRef, ProviderFiles, Result,
    anthropic::{AnthropicMessages, batch::AnthropicBatch, presets as anthropic_presets},
    batch::{
        BatchDelivery, BatchItem, BatchResults, ItemOutcome, ItemResult, JsonlResults,
        ResultLimits, bind_batch_input,
    },
    gemini::{GeminiGenerate, batch::GeminiBatch, presets as gemini_presets},
    http::ServiceBinding,
    openai::{batch::decode_record, files::OpenAiFiles, presets as openai_presets},
    operation::{InferenceOperation, JobPhase, JobRef},
    testing::files_server::{Answer, Server},
};
async fn consume<S: Send, T: Send>(
    port: &dyn BatchResults<Source = S, Output = T>,
    source: S,
    limits: ResultLimits,
) -> Result<Option<Vec<ItemResult<T>>>> {
    match port.open_results(source, limits).await? {
        BatchDelivery::Items(items) => items.try_collect().await.map(Some),
        BatchDelivery::Snapshot(_) => Ok(None),
    }
}

// A single application signature: its caller never sees a vendor DTO or needs
// to select a mapper before reading the assistant's parts and origin.
pub(super) async fn messages_from(
    port: &dyn BatchResults<Source = JobRef, Output = Message>,
    job: JobRef,
    limits: ResultLimits,
) -> Result<Option<Vec<ItemResult<Message>>>> {
    consume(port, job, limits).await
}

pub(super) fn reference(model: &ModelRef, id: &str) -> Result<JobRef> {
    JobRef::new(
        InferenceOperation::Batch,
        model.provider.clone(),
        Some("space".into()),
        id,
    )
}

#[derive(serde::Deserialize)]
struct Completion {
    id: String,
}

#[tokio::test]
async fn a_job_reader_and_scoped_file_reader_preserve_their_actual_output() -> Result<()> {
    let model: ModelRef = ModelRef::new("host".parse()?, "my-model".parse()?);
    let messages = Server::start(vec![Answer::bytes(
        br#"{"custom_id":"completed","result":{"type":"succeeded","message":{"type":"message","role":"assistant","model":"reported-revision","id":"msg_complete","content":[{"type":"text","text":"answer"}],"stop_reason":"max_tokens","usage":{"input_tokens":3,"output_tokens":4}}}}"#,
    )]);
    let profile = preset_profile(
        anthropic_presets::batch()?,
        &model,
        &messages.base,
        norte::http::AuthScheme::header("x-api-key", "fixture"),
    )?;
    let model_port = AnthropicMessages::new(
        norte::http::ServiceBinding::builder(profile)
            .build()?
            .bind_reference(model.clone())?,
        GenerationCapabilities::default(),
    )?;
    let native = AnthropicBatch::new(model_port, Some("space".into()));
    // Submission-input adaptation must not erase the independent result port.
    let native = bind_batch_input(native, Ok::<Vec<BatchItem>, Error>);
    let rows = messages_from(&native, reference(&model, "m1")?, ResultLimits::default())
        .await?
        .expect("native message results");
    assert!(
        matches!(&rows[0].outcome,ItemOutcome::Succeeded(r) if r.text()=="answer" && r.origin.as_ref().is_some_and(|o|o.model.model.as_str()=="reported-revision" && o.finish_reason==norte::FinishReason::Length && o.usage.output_tokens==Some(4)))
    );
    assert_eq!(messages.one().path(), "/messages/batches/m1/results");

    let files = Server::start(vec![Answer::bytes(
        br#"{"custom_id":"c","response":{"status_code":200,"body":{"id":"answer1"}}}
{"custom_id":"bad","error":{"code":"rejected","message":"invalid row"}}"#,
    )]);
    let profile = norte::http::VendorProfile::builder()
        .preset(openai_presets::responses()?)
        .auth(norte::http::AuthScheme::bearer("fixture"))
        .provider(model.provider.clone())
        .wire(norte_openai::WIRE_FILES)
        .base_url(&files.base)
        .endpoint(norte::http::Endpoint::Files, "files")
        .build()?;
    let port = OpenAiFiles::new(ServiceBinding::builder(profile).build()?)?.with_scope("space");
    let file = ProviderFileRef::new(model.provider.clone(), "file-1");
    assert!(matches!(
        port.download(&file).await,
        Err(Error::ProviderFileUnavailable { .. })
    ));
    let body = port.download(&file.with_scope("space")).await?.body;
    let rows = consume(
        &JsonlResults::new(decode_record::<Completion>),
        body,
        ResultLimits::default(),
    )
    .await?
    .expect("authorized body");
    assert!(matches!(&rows[0].outcome,ItemOutcome::Succeeded(r) if r.id=="answer1"));
    assert!(matches!(&rows[1].outcome,ItemOutcome::Failed{code,..} if code=="rejected"));
    assert_eq!(files.one().path(), "/files/file-1/content");
    Ok(())
}

pub(super) fn inline(rows: &str) -> Answer {
    Answer::json(&format!(
        r#"{{"name":"batches/1","metadata":{{"state":"BATCH_STATE_SUCCEEDED"}},"response":{{"inlinedResponses":{{"inlinedResponses":[{rows}]}}}}}}"#
    ))
}
#[tokio::test]
async fn inline_items_empty_active_and_external_file_are_distinct() -> Result<()> {
    const ROW: &str = r#"{"metadata":{"key":"r"},"response":{"responseId":"answer1","modelVersion":"reported-revision","candidates":[{"content":{"role":"model","parts":[{"text":"answer"}]},"finishReason":"MAX_TOKENS"}],"usageMetadata":{"candidatesTokenCount":4}}}"#;
    let server = Server::start(vec![
        inline(ROW),
        inline(""),
        inline(ROW),
        inline(ROW),
        Answer::json(r#"{"name":"batches/1","metadata":{"state":"BATCH_STATE_RUNNING"}}"#),
        Answer::json(
            r#"{"name":"batches/1","metadata":{"state":"BATCH_STATE_SUCCEEDED"},"response":{"responsesFile":"files/result"}}"#,
        ),
        Answer::json(r#"{"name":"batches/1","metadata":{"state":"BATCH_STATE_SUCCEEDED"}}"#),
        inline(&format!("{ROW},{ROW}")),
        inline(r#"{"metadata":{"key":"r"},"response":42}"#),
    ]);
    let model: ModelRef = ModelRef::new("host".parse()?, "my-model".parse()?);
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
    let exact = ResultLimits {
        line_bytes: ROW.len(),
        records: 1,
    };
    let rows = messages_from(&port, job.clone(), exact)
        .await?
        .expect("inline");
    assert!(
        matches!(&rows[0].outcome,ItemOutcome::Succeeded(g) if g.text()=="answer" && g.origin.as_ref().is_some_and(|o| o.model.model.as_str()=="reported-revision" && o.finish_reason==norte::FinishReason::Length && o.usage.output_tokens==Some(4)))
    );
    let zero = ResultLimits {
        line_bytes: 0,
        records: 0,
    };
    assert!(
        consume(&port, job.clone(), zero)
            .await?
            .expect("known empty array")
            .is_empty()
    );
    for limits in [
        zero,
        ResultLimits {
            line_bytes: ROW.len() - 1,
            records: 1,
        },
    ] {
        assert!(matches!(
            consume(&port, job.clone(), limits).await,
            Err(Error::LimitExceeded { .. })
        ));
    }
    let BatchDelivery::Snapshot(running) = port.open_results(job.clone(), exact).await? else {
        panic!("job is running")
    };
    assert_eq!(running.phase, Some(JobPhase::Running));
    let BatchDelivery::Snapshot(external) = port.open_results(job.clone(), exact).await? else {
        panic!("output is a file")
    };
    assert_eq!(
        external.output.expect("scoped file").scope.as_deref(),
        Some("space")
    );
    let BatchDelivery::Snapshot(no_output) = port.open_results(job.clone(), exact).await? else {
        panic!("no inline body or file was returned")
    };
    assert_eq!(no_output.phase, Some(JobPhase::Succeeded));
    assert!(no_output.output.is_none());
    assert!(matches!(
        consume(&port, job.clone(), ResultLimits::default()).await,
        Err(Error::Codec(_))
    ));
    assert!(consume(&port, job, ResultLimits::default()).await.is_err());
    assert_eq!(server.recorded().len(), 9);
    Ok(())
}
