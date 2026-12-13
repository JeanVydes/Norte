//! Gemini Developer API Batch with an inline, caller-correlated request.
//!
//! ```sh
//! GEMINI_API_KEY=... GEMINI_BATCH_MODEL=... cargo run --manifest-path examples/cookbook/Cargo.toml --example batch_gemini
//! ```

use std::{error::Error, time::Duration};

use norte::batch::{BatchControl, BatchItem, ItemId, ItemOutcome, NativeBatch};
use norte::gemini::{
    GeminiGenerate, WIRE_GENERATE,
    batch::{GeminiBatch, GeminiBatchInput, GeminiSubmission},
};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::operation::JobPhase;
use norte::{GenerationCapabilities, Message, Model, ModelRequest};

fn terminal(job: &norte::batch::BatchJob) -> bool {
    job.phase.as_ref().and_then(JobPhase::is_terminal) == Some(true)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("google")
        .wire(WIRE_GENERATE)
        .base_url("https://generativelanguage.googleapis.com/v1beta")
        .endpoint(
            Endpoint::Inference,
            "models/{model}:streamGenerateContent?alt=sse",
        )
        .endpoint(
            Endpoint::InferenceBlocking,
            "models/{model}:generateContent",
        )
        .endpoint(Endpoint::CountTokens, "models/{model}:countTokens")
        .endpoint(Endpoint::BatchJobs, "batches")
        .endpoint(Endpoint::BatchSubmit, "models/{model}:batchGenerateContent")
        .endpoint(Endpoint::BatchList, "batches")
        .auth(AuthScheme::header(
            "x-goog-api-key",
            std::env::var("GEMINI_API_KEY")?,
        ))
        .build()?;
    let model = ServiceBinding::builder(profile)
        .build()?
        .bind_model(std::env::var("GEMINI_BATCH_MODEL")?)?;
    let generation = GeminiGenerate::new(model, GenerationCapabilities::default())?;
    let batch = GeminiBatch::new(generation.clone(), None).with_byte_limit(1_000_000);
    let request = ModelRequest::new(
        generation.reference().clone(),
        vec![Message::user("Reply with the word ready.")],
    );
    let mut job = batch
        .submit(GeminiSubmission {
            display_name: "norte cookbook batch".into(),
            input: GeminiBatchInput::Inline(vec![BatchItem {
                id: ItemId::new("cookbook-item")?,
                request,
            }]),
        })
        .await?;
    println!(
        "submitted Gemini batch {} phase={:?}",
        job.reference.id(),
        job.phase
    );
    for _ in 0..8 {
        if terminal(&job) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
        job = batch.retrieve(&job.reference).await?;
    }
    if !terminal(&job) {
        let requested = batch.cancel(&job.reference).await?;
        println!(
            "still running; cancellation requested, phase={:?}",
            requested.phase
        );
        return Ok(());
    }
    if let Some(rows) = batch.inline_results(&job.reference).await? {
        for row in rows {
            match row.outcome {
                ItemOutcome::Succeeded(_) => {
                    println!("item {} succeeded", row.id.as_str());
                }
                ItemOutcome::Failed { code, .. } => {
                    println!("item {} failed with {code}", row.id.as_str());
                }
                ItemOutcome::Cancelled => println!("item {} cancelled", row.id.as_str()),
                ItemOutcome::Expired => println!("item {} expired", row.id.as_str()),
            }
        }
    } else {
        println!("results are not inline; retrieve the Files-backed result with the matching port");
    }
    Ok(())
}
