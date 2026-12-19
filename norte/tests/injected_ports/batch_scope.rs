//! The host separates independently routed collections even under one provider identity.
use super::preset_profile;
use norte::{
    Error, GenerationCapabilities, ModelRef, Result,
    anthropic::{AnthropicMessages, batch::AnthropicBatch, presets as anthropic_presets},
    batch::BatchControl,
    http::{Endpoint, ServiceBinding},
    openai::{batch::OpenAiBatch, presets as openai_presets},
    operation::{InferenceOperation, JobPhase, JobRef},
    testing::files_server::{Answer, Server},
};

async fn wrong_scope(control: &dyn BatchControl, reference: &JobRef) {
    assert!(matches!(
        control.retrieve(reference).await,
        Err(Error::InvalidInput(_))
    ));
    assert!(matches!(
        control.cancel(reference).await,
        Err(Error::InvalidInput(_))
    ));
}

#[tokio::test]
async fn collection_namespace_is_checked_before_lookup_or_cancellation() -> Result<()> {
    let model: ModelRef = ModelRef::new("one-host".parse()?, "selection".parse()?);
    let first = Server::start(vec![Answer::json(
        r#"{"id":"shared-id","status":"completed"}"#,
    )]);
    let second = Server::start(vec![Answer::json(
        r#"{"id":"shared-id","processing_status":"ended","request_counts":{"processing":0,"succeeded":1,"errored":0,"canceled":0,"expired":0}}"#,
    )]);
    let p = preset_profile(
        openai_presets::batch()?,
        &model,
        &first.base,
        norte::http::AuthScheme::bearer("fixture"),
    )?
    .into_builder()
    .endpoint(Endpoint::BatchJobs, "first/assigned")
    .build()?;
    let a = OpenAiBatch::new(
        ServiceBinding::builder(p).build()?,
        Some("one-account/first-collection".into()),
    );
    let p = preset_profile(
        anthropic_presets::batch()?,
        &model,
        &second.base,
        norte::http::AuthScheme::header("x-api-key", "fixture"),
    )?
    .into_builder()
    .endpoint(Endpoint::BatchJobs, "second/assigned")
    .build()?;
    let b = AnthropicBatch::new(
        AnthropicMessages::new(
            norte::http::ServiceBinding::builder(p)
                .build()?
                .bind_reference(model.clone())?,
            GenerationCapabilities::default(),
        )?,
        Some("one-account/second-collection".into()),
    );
    let key = |scope: &str| {
        JobRef::new(
            InferenceOperation::Batch,
            model.provider.clone(),
            Some(scope.into()),
            "shared-id",
        )
    };
    let first_key = key("one-account/first-collection")?;
    let second_key = key("one-account/second-collection")?;
    wrong_scope(&a, &second_key).await;
    wrong_scope(&b, &first_key).await;
    assert!(first.recorded().is_empty());
    assert!(second.recorded().is_empty());
    for (control, key) in [(&a as &dyn BatchControl, &first_key), (&b, &second_key)] {
        let job = control.retrieve(key).await?;
        assert_eq!(&job.reference, key);
        assert_eq!(job.phase, Some(JobPhase::Succeeded));
    }
    assert_eq!(first.one().path(), "/first/assigned/shared-id");
    assert_eq!(second.one().path(), "/second/assigned/shared-id");
    Ok(())
}
