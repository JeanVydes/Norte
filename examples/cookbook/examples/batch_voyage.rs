//! Submit and inspect a Voyage native rerank batch with a host-preuploaded JSONL file.
//!
//! ```sh
//! VOYAGE_API_KEY=... VOYAGE_MODEL=... VOYAGE_BATCH_INPUT_FILE_ID=... \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example batch_voyage
//! ```
//!
//! Norte has no Voyage ProviderFiles adapter. Upload the synthetic JSONL input
//! with the host's Voyage Files integration first. This recipe only submits
//! and polls the native job; download and delete returned file IDs through that
//! same host integration.

use std::{error::Error, time::Duration};

use norte::batch::{BatchControl, FileOperation, NativeBatch, Submission};
use norte::http::ported::file_jobs::FileBatch;
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::operation::JobPhase;
use norte::{ModelId, ModelRef, ProviderFileRef, ProviderId};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = ModelRef::new(
        ProviderId::new("voyage")?,
        ModelId::new(std::env::var("VOYAGE_MODEL")?)?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("voyage.batch")
        .base_url("https://api.voyageai.com/v1")
        .endpoint(Endpoint::BatchJobs, "batches")
        .auth(AuthScheme::bearer(std::env::var("VOYAGE_API_KEY")?))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model)?;
    let batches = FileBatch::new(norte::voyage::batch::Batches, binding, None)?;
    let input = ProviderFileRef::new(
        ProviderId::new("voyage")?,
        std::env::var("VOYAGE_BATCH_INPUT_FILE_ID")?,
    );
    let mut job = batches
        .submit(Submission {
            operation: FileOperation::Rerank,
            files: vec![input],
        })
        .await?;
    println!(
        "submitted Voyage batch {} phase={:?}",
        job.reference.id(),
        job.phase
    );

    for _ in 0..8 {
        if job.phase.as_ref().and_then(JobPhase::is_terminal) == Some(true) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
        job = batches.retrieve(&job.reference).await?;
        println!("batch phase={:?}, counts={:?}", job.phase, job.counts);
    }
    println!(
        "output file: {:?}; error file: {:?}",
        job.output, job.errors
    );
    println!(
        "job reference: {}; continue polling with the same account and model",
        job.reference.id()
    );
    Ok(())
}
