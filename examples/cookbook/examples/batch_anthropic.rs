//! Native Messages Batch submission, bounded status checks and streaming results.
//!
//! ```sh
//! ANTHROPIC_API_KEY=... ANTHROPIC_MODEL=... cargo run --manifest-path examples/cookbook/Cargo.toml --example batch_anthropic
//! ```

use std::{error::Error, time::Duration};

use futures_util::StreamExt;
use norte::anthropic::{AnthropicMessages, WIRE_MESSAGES, batch::AnthropicBatch};
use norte::batch::{BatchControl, BatchItem, ItemId, ItemOutcome, NativeBatch, ResultLimits};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::operation::JobPhase;
use norte::{GenerationCapabilities, Message, Model, ModelRequest};

fn terminal(job: &norte::batch::BatchJob) -> bool {
    job.phase.as_ref().and_then(JobPhase::is_terminal) == Some(true)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("anthropic")
        .wire(WIRE_MESSAGES)
        .base_url("https://api.anthropic.com/v1")
        .endpoint(Endpoint::Inference, "messages")
        .endpoint(Endpoint::BatchJobs, "messages/batches")
        .endpoint(Endpoint::CountTokens, "messages/count_tokens")
        .header("anthropic-version", "2023-06-01")
        .auth(AuthScheme::header(
            "x-api-key",
            std::env::var("ANTHROPIC_API_KEY")?,
        ))
        .build()?;
    let model = ServiceBinding::builder(profile)
        .build()?
        .bind_model(std::env::var("ANTHROPIC_MODEL")?)?;
    let messages = AnthropicMessages::new(model, GenerationCapabilities::default())?;
    let batch = AnthropicBatch::new(messages.clone(), None).with_byte_limit(8 * 1024 * 1024);
    let input = vec![BatchItem {
        id: ItemId::new("cookbook-item")?,
        request: ModelRequest::new(
            messages.reference().clone(),
            vec![Message::user("Reply with the word ready.")],
        ),
    }];
    let mut job = batch.submit(input).await?;
    println!(
        "submitted Messages batch {} phase={:?}",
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
        println!("still running; cancellation phase={:?}", requested.phase);
        return Ok(());
    }
    let mut rows = batch
        .results_stream(&job.reference, ResultLimits::default())
        .await?;
    for _ in 0..100 {
        let Some(row) = rows.next().await else {
            break;
        };
        let row = row?;
        match row.outcome {
            ItemOutcome::Succeeded(response) => println!(
                "item {} message={} stop_reason={}",
                row.id.as_str(),
                response.id,
                response.stop_reason
            ),
            ItemOutcome::Failed { code, .. } => {
                println!("item {} failed with {code}", row.id.as_str());
            }
            ItemOutcome::Cancelled => println!("item {} cancelled", row.id.as_str()),
            ItemOutcome::Expired => println!("item {} expired", row.id.as_str()),
        }
    }
    println!("job status is provider-owned; the caller owns its retention policy");
    Ok(())
}
