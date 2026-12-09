//! Runtime and control descriptors bind independently; neither borrows the other's auth or routes.
use norte_bedrock::presets::bedrock_presets;
use norte_core::{ModelRef, Result, operation::InferenceOperation as Op};
use norte_http::{AuthScheme, Endpoint};

#[test]
fn regions_have_separate_service_planes_and_credentials_are_bound_per_use() -> Result<()> {
    let [runtime, control] = bedrock_presets("eu-west-1")?;
    assert_eq!(runtime.provider(), control.provider());
    assert_ne!(runtime.wire(), control.wire());
    assert_eq!(
        runtime.base_url().host_str(),
        Some("bedrock-runtime.eu-west-1.amazonaws.com")
    );
    assert_eq!(
        control.base_url().host_str(),
        Some("bedrock.eu-west-1.amazonaws.com")
    );
    assert!(
        control
            .routes()
            .iter()
            .all(|r| r.operation == Some(Op::Batch))
    );
    let model: ModelRef = "bedrock/user-model".parse()?;
    assert!(runtime.profile(AuthScheme::None).is_err());
    let user = runtime.profile(AuthScheme::bearer("runtime-fixture"))?;
    let job = control.profile(AuthScheme::bearer("control-fixture"))?;
    let ranking = norte_bedrock::presets::bedrock_rerank_preset("eu-west-1")?;
    assert!(
        ranking
            .profile(AuthScheme::bearer("not-an-agent-runtime-credential"))
            .is_err()
    );
    let sign = |region: &str, service: &str| {
        AuthScheme::AwsSigV4(norte_http::AwsSigV4::new(
            norte_http::AwsCredentials::new("fixture-id", "fixture-secret"),
            norte_http::AwsSigningConfig::new(region, service),
        ))
    };
    assert!(ranking.profile(sign("eu-west-1", "bedrock")).is_ok());
    assert!(ranking.profile(sign("us-east-1", "bedrock")).is_err());
    assert!(
        ranking
            .profile(sign("eu-west-1", "bedrock-agent-runtime"))
            .is_err()
    );
    assert_eq!(
        ranking.base_url().host_str(),
        Some("bedrock-agent-runtime.eu-west-1.amazonaws.com")
    );
    assert!(user.endpoint_for(&model, Endpoint::BatchJobs).is_err());
    assert!(job.endpoint_for(&model, Endpoint::Inference).is_err());
    assert_eq!(
        job.collection_route(Endpoint::BatchJobs)?,
        "model-invocation-job"
    );
    assert!(bedrock_presets("x.example/foreign").is_err());
    Ok(())
}
