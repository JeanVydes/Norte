//! The host separates independently routed collections even under one provider identity.
use norte::{
    Capabilities, Error, ModelRef, Result,
    anthropic::{AnthropicMessages, batch::AnthropicBatch, presets::anthropic_batch_preset},
    batch::BatchControl,
    http::{Endpoint, HttpClient, WireAdapter},
    openai::{batch::OpenAiBatch, presets::openai_batch_preset},
    operation::{InferenceOperation, JobPhase, JobRef},
    testing::files_server::{Answer, Server},
};
use std::sync::Arc;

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
    let model: ModelRef = "one-host/selection".parse()?;
    let first = Server::start(vec![Answer::json(
        r#"{"id":"shared-id","status":"completed"}"#,
    )]);
    let second = Server::start(vec![Answer::json(
        r#"{"id":"shared-id","processing_status":"ended","request_counts":{"processing":0,"succeeded":1,"errored":0,"canceled":0,"expired":0}}"#,
    )]);
    let mut p = openai_batch_preset()?
        .profile(norte::http::AuthScheme::bearer("fixture"))?
        .with_endpoint(Endpoint::BatchJobs, "first/assigned");
    p.provider = model.provider.clone();
    p.base_url = first.base.parse().expect("loopback");
    let a = OpenAiBatch::new(
        p,
        Arc::new(HttpClient::new()?),
        Some("one-account/first-collection".into()),
    );
    let mut p = anthropic_batch_preset()?
        .profile(norte::http::AuthScheme::header("x-api-key", "fixture"))?
        .with_endpoint(Endpoint::BatchJobs, "second/assigned");
    p.provider = model.provider.clone();
    p.base_url = second.base.parse().expect("loopback");
    let b = AnthropicBatch::new(
        AnthropicMessages::new(model.clone(), p, Capabilities::default())?,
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
