//! Submit and inspect a Mistral native file batch with a host-preuploaded JSONL file.
//!
//! ```sh
//! MISTRAL_API_KEY=... MISTRAL_MODEL=... MISTRAL_BATCH_INPUT_FILE_ID=... \
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example batch_mistral
//! ```
//!
//! Norte has no Mistral ProviderFiles adapter. Upload the synthetic JSONL input
//! with the host's Mistral Files integration first. This recipe only submits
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
        ProviderId::new("mistral")?,
        ModelId::new(std::env::var("MISTRAL_MODEL")?)?,
    );
    let profile = VendorProfile::builder()
        .provider(model.provider.clone())
        .wire("mistral.batch")
        .base_url("https://api.mistral.ai/v1")
        .endpoint(Endpoint::BatchJobs, "batch/jobs")
        .auth(AuthScheme::bearer(std::env::var("MISTRAL_API_KEY")?))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(model)?;
    let batches = FileBatch::new(norte::mistral::batch::Jobs, binding, None)?;
    let input = ProviderFileRef::new(
        ProviderId::new("mistral")?,
        std::env::var("MISTRAL_BATCH_INPUT_FILE_ID")?,
    );
    let mut job = batches
        .submit(Submission {
            operation: FileOperation::Embeddings,
            files: vec![input],
        })
        .await?;
    println!(
        "submitted Mistral batch {} phase={:?}",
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
