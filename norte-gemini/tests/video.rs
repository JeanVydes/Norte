//! Cloud Veo storage-backed submission, scoped status retrieval and terminal artifacts.
use norte_core::{
    Error, MediaKind, MediaPart, MediaSource, MimeType, ModelRef, Result,
    operation::{InferenceOperation, JobPhase, JobRef},
    video::{VideoAspect, VideoCondition, VideoJobs, VideoRendering, VideoRequest},
};
use norte_gemini::video::{CloudVeo, VeoRendering};
use norte_http::{Endpoint, ServiceBinding, VendorProfile};
use norte_testing::files_server::{Answer, Server};
const RESOURCE: &str = "projects/team/locations/region/publishers/google/models/video-model";
fn name() -> String {
    format!("{RESOURCE}/operations/abc")
}
fn port(server: &Server) -> Result<(CloudVeo, ModelRef)> {
    port_with_rendering(server, VeoRendering::default())
}
fn port_with_rendering(server: &Server, rendering: VeoRendering) -> Result<(CloudVeo, ModelRef)> {
    let profile = VendorProfile::builder()
        .provider("cloud")
        .wire(norte_gemini::WIRE_CLOUD_VEO)
        .base_url(&server.base)
        .endpoint(
            Endpoint::VideoGeneration,
            format!("{RESOURCE}:predictLongRunning"),
        )
        .endpoint(
            Endpoint::VideoOperation,
            format!("{RESOURCE}:fetchPredictOperation"),
        )
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "video-model".parse()?);
    Ok((
        CloudVeo::builder(
            ServiceBinding::builder(profile)
                .build()?
                .bind_reference(model.clone())?,
        )
        .project("team")
        .location("region")
        .rendering(rendering)
        .build()?,
        model,
    ))
}

#[test]
fn cloud_veo_rejects_another_wire_before_http() -> Result<()> {
    let server = Server::start(vec![]);
    let profile = VendorProfile::builder()
        .provider("google-cloud")
        .wire(norte_gemini::WIRE_GENERATE)
        .base_url(&server.base)
        .endpoint(Endpoint::VideoGeneration, "models/video:predictLongRunning")
        .endpoint(
            Endpoint::VideoOperation,
            "models/video:fetchPredictOperation",
        )
        .build()?;
    let model = ModelRef::new(profile.provider().clone(), "video-model".parse()?);
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model)?;
    assert!(
        CloudVeo::builder(binding)
            .project("team")
            .location("region")
            .build()
            .is_err()
    );
    assert!(server.recorded().is_empty());
    Ok(())
}
#[tokio::test]
async fn video_submission_polling_and_extension_preserve_native_states() -> Result<()> {
    let pending = serde_json::json!({"name":name()});
    let done = serde_json::json!({"name":name(),"done":true,"response":{"videos":[{"gcsUri":"gs://bucket/result.mp4","mimeType":"video/mp4"}],"raiMediaFilteredCount":0}});
    let failed =
        serde_json::json!({"name":name(),"done":true,"error":{"code":9,"message":"fixture"}});
    let invalid = serde_json::json!({"name":name(),"done":true});
    let server = Server::start(
        [&pending, &done, &pending, &failed, &invalid]
            .map(|v| Answer::json(&v.to_string()))
            .into(),
    );
    let (api, model) = port(&server)?;
    let request =
        |condition| VideoRequest::new(model.clone(), "a leaf", condition, "gs://bucket/output/");
    let foreign = JobRef::new(
        InferenceOperation::VideoGeneration,
        model.provider.clone(),
        Some("other".into()),
        name(),
    )?;
    assert!(matches!(
        api.retrieve(&foreign).await,
        Err(Error::InvalidInput(_))
    ));
    let first = api.submit(request(VideoCondition::Text)).await?;
    assert_eq!(first.phase, None);
    let complete = api.retrieve(&first.job).await?;
    assert_eq!(complete.phase, Some(JobPhase::Succeeded));
    assert_eq!(complete.filtered, Some(0));
    let clip = complete.videos.into_iter().next().expect("artifact");
    let edit = api.submit(request(VideoCondition::Extend(clip))).await?;
    assert_eq!(edit.job.operation(), InferenceOperation::VideoEditing);
    let failure = api.retrieve(&edit.job).await?;
    assert_eq!(failure.error_code, Some(9));
    assert_eq!(failure.phase, Some(JobPhase::Failed));
    assert!(matches!(
        api.retrieve(&edit.job).await,
        Err(Error::Codec(_))
    ));
    let bad = MediaPart::new(
        MediaKind::Image,
        MediaSource::Url("https://example.invalid/image".into()),
        MimeType::new("image/png")?,
    );
    assert!(
        api.submit(request(VideoCondition::FirstFrame(bad)))
            .await
            .is_err()
    );
    let r = server.recorded.lock().expect("recorder");
    assert_eq!(r.len(), 5);
    assert!(r[0].path().ends_with(":predictLongRunning"));
    assert!(r[1].path().ends_with(":fetchPredictOperation"));
    let poll: serde_json::Value = serde_json::from_slice(&r[1].body)?;
    assert_eq!(poll["operationName"], name());
    let extend: serde_json::Value = serde_json::from_slice(&r[2].body)?;
    assert_eq!(
        extend["instances"][0]["video"]["gcsUri"],
        "gs://bucket/result.mp4"
    );
    Ok(())
}

#[tokio::test]
async fn optional_video_controls_are_scoped_to_the_configured_deployment() -> Result<()> {
    use std::num::NonZeroU8;
    let server = Server::start(vec![Answer::json(
        &serde_json::json!({"name":name()}).to_string(),
    )]);
    let (api, model) = port(&server)?;
    let request = || {
        VideoRequest::new(
            model.clone(),
            "leaf",
            VideoCondition::Text,
            "gs://bucket/out/",
        )
        .with_rendering(VideoRendering {
            count: NonZeroU8::new(2),
            aspect: Some(VideoAspect::Portrait),
            seed: Some(0),
            ..VideoRendering::default()
        })
    };
    assert!(matches!(
        api.submit(request()).await,
        Err(Error::Capability { .. })
    ));
    assert!(server.recorded().is_empty());
    let enabled = VeoRendering {
        max_samples: NonZeroU8::new(2),
        aspects: [VideoAspect::Portrait].into(),
        seed: true,
        ..VeoRendering::default()
    };
    let (api, _) = port_with_rendering(&server, enabled)?;
    api.submit(request()).await?;
    let body: serde_json::Value = serde_json::from_slice(&server.one().body)?;
    assert_eq!(body["parameters"]["seed"], 0);
    assert_eq!(body["parameters"]["aspectRatio"], "9:16");
    assert_eq!(body["parameters"]["sampleCount"], 2);
    Ok(())
}
