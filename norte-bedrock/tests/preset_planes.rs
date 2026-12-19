//! Runtime and control descriptors bind independently; neither borrows the other's auth or routes.
use norte_bedrock::presets;
use norte_core::{ModelRef, Result, operation::InferenceOperation as Op};
use norte_http::{AuthScheme, Endpoint, VendorProfile};

#[test]
fn regions_have_separate_service_planes_and_credentials_are_bound_per_use() -> Result<()> {
    let [runtime, control, _rerank] = presets::all("eu-west-1")?;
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
    let model = ModelRef::new("bedrock".parse()?, "user-model".parse()?);
    let user = VendorProfile::builder()
        .preset(runtime)
        .allow_unlisted_auth()
        .auth(AuthScheme::None)
        .build()?;
    let job = VendorProfile::builder()
        .preset(control)
        .allow_unlisted_auth()
        .auth(AuthScheme::header("x-test", "control-only"))
        .build()?;
    assert!(matches!(user.auth(), AuthScheme::None));
    assert_eq!(job.auth().headers()?.len(), 1);
    assert!(user.endpoint_for(&model, Endpoint::BatchJobs).is_err());
    assert!(job.endpoint_for(&model, Endpoint::Inference).is_err());
    assert_eq!(
        job.collection_route(Endpoint::BatchJobs)?,
        "model-invocation-job"
    );
    assert!(presets::all("x.example/foreign").is_err());
    Ok(())
}
