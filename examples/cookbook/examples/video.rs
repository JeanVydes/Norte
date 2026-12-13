//! Cloud Veo submits an asynchronous job whose output remains in host-owned GCS.
//!
//! ```sh
//! CLOUD_REGION=us-central1 CLOUD_PROJECT=... CLOUD_ACCESS_TOKEN=... \\
//! VEO_MODEL=... VEO_OUTPUT_URI=gs://bucket/output/ \\
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example video
//! ```
//!
//! This is the Cloud prediction API, not Gemini Developer API `generateContent`.
//! The host controls polling and retrieves the returned storage URI using its
//! Cloud Storage client. Norte does not download or delete that artifact.

use std::{error::Error, time::Duration};

use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::operation::JobPhase;
use norte::video::{VideoCondition, VideoJobs, VideoRequest};
use norte::{ModelId, ModelRef, ProviderId};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let region = std::env::var("CLOUD_REGION")?;
    let project = std::env::var("CLOUD_PROJECT")?;
    let model = ModelRef::new(
        ProviderId::new("google-cloud")?,
        ModelId::new(std::env::var("VEO_MODEL")?)?,
    );
    let resource = format!(
        "projects/{project}/locations/{region}/publishers/google/models/{}",
        model.model
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire(norte::gemini::WIRE_CLOUD_VEO)
        .base_url(format!("https://{region}-aiplatform.googleapis.com/v1"))
        .endpoint(
            Endpoint::VideoGeneration,
            format!("{resource}:predictLongRunning"),
        )
        .endpoint(
            Endpoint::VideoOperation,
            format!("{resource}:fetchPredictOperation"),
        )
        .auth(AuthScheme::bearer(std::env::var("CLOUD_ACCESS_TOKEN")?))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model.clone())?;
    let video = norte::gemini::video::CloudVeo::builder(binding)
        .project(project)
        .location(region)
        .build()?;
    let destination = std::env::var("VEO_OUTPUT_URI")?;
    let mut snapshot = video
        .submit(VideoRequest::new(
            model,
            "A small synthetic blue paper kite moving across a clear sky.",
            VideoCondition::Text,
            destination,
        ))
        .await?;
    let job = snapshot.job.clone();
    println!("submitted job {} phase={:?}", job.id(), snapshot.phase);

    for artifact in &snapshot.videos {
        println!("output media URL: {:?}", artifact.source);
    }

    for _ in 0..12 {
        if snapshot.phase.as_ref().and_then(JobPhase::is_terminal) == Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
        snapshot = video.retrieve(&job).await?;
        println!("job phase={:?}", snapshot.phase);
        for artifact in &snapshot.videos {
            println!("output media URL: {:?}", artifact.source);
        }
        if snapshot.phase.as_ref().and_then(JobPhase::is_terminal) == Some(true) {
            break;
        }
    }
    println!(
        "job namespace: {:?}; stop polling or continue from the saved reference",
        job.scope()
    );
    Ok(())
}
