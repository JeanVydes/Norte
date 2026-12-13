//! Submit, inspect and read one small OpenAI native batch.
//!
//! ```sh
//! OPENAI_API_KEY=... OPENAI_MODEL=... cargo run --manifest-path examples/cookbook/Cargo.toml --example batch_openai
//! ```
//!
//! Polling belongs to this host and is bounded here. The input/output files
//! are deleted only after the job reaches a terminal state; an unfinished job
//! keeps its input file available for the provider.

use std::{collections::BTreeSet, error::Error, time::Duration};

use bytes::Bytes;
use futures_util::StreamExt;
use norte::batch::{
    BatchControl, BatchDelivery, BatchItem, BatchResults, ItemId, ItemOutcome, JsonlResults,
    NativeBatch, ResultLimits,
};
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::openai::batch::{BatchEndpoint, BatchInput, OpenAiBatch};
use norte::{
    FileSource, FileUploadRequest, GenerationCapabilities, Message, MimeType, Model, ModelRequest,
    ProviderFileRef, ProviderFiles, operation::JobPhase,
};
use serde_json::Value;

fn terminal(job: &norte::batch::BatchJob) -> bool {
    job.phase.as_ref().and_then(JobPhase::is_terminal) == Some(true)
}

fn chat_model() -> Result<norte::openai::OpenAiChat, Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("openai")
        .wire(norte::openai::WIRE_CHAT)
        .base_url("https://api.openai.com/v1")
        .endpoint(Endpoint::Inference, "chat/completions")
        .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
        .build()?;
    let model = ServiceBinding::builder(profile)
        .build()?
        .bind_model(std::env::var("OPENAI_MODEL")?)?;
    Ok(norte::openai::OpenAiChat::new(
        model,
        GenerationCapabilities::default(),
    )?)
}

fn batch_service() -> Result<ServiceBinding, Box<dyn Error>> {
    Ok(ServiceBinding::builder(
        VendorProfile::builder()
            .provider("openai")
            .wire(norte::openai::WIRE_BATCH)
            .base_url("https://api.openai.com/v1")
            .endpoint(Endpoint::BatchJobs, "batches")
            .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
            .build()?,
    )
    .build()?)
}

fn files_service() -> Result<ServiceBinding, Box<dyn Error>> {
    Ok(ServiceBinding::builder(
        VendorProfile::builder()
            .provider("openai")
            .wire(norte::openai::WIRE_FILES)
            .base_url("https://api.openai.com/v1")
            .endpoint(Endpoint::Files, "files")
            .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?))
            .build()?,
    )
    .build()?)
}

async fn print_results(
    files: &dyn ProviderFiles,
    reference: &ProviderFileRef,
) -> Result<(), Box<dyn Error>> {
    let download = files.download(reference).await?;
    let reader = JsonlResults::new(norte::openai::batch::decode_record::<Value>);
    let BatchDelivery::Items(mut rows) = reader
        .open_results(download.body, ResultLimits::default())
        .await?
    else {
        return Err("a downloaded batch result cannot be a job snapshot".into());
    };
    while let Some(row) = rows.next().await {
        match row?.outcome {
            ItemOutcome::Succeeded(body) => println!("batch row succeeded: {body}"),
            ItemOutcome::Failed { code, .. } => println!("batch row failed with {code}"),
            ItemOutcome::Cancelled => println!("batch row was cancelled"),
            ItemOutcome::Expired => println!("batch row expired"),
        }
    }
    Ok(())
}

async fn cleanup_files(
    files: &dyn ProviderFiles,
    references: impl IntoIterator<Item = Option<ProviderFileRef>>,
) -> Result<(), Box<dyn Error>> {
    let mut seen = BTreeSet::new();
    let mut failures = Vec::new();
    for reference in references.into_iter().flatten() {
        if !seen.insert(reference.id.clone()) {
            continue;
        }
        match files.delete(&reference).await {
            Ok(deletion) if deletion.deleted => {}
            Ok(_) => failures.push(format!(
                "provider did not confirm deletion of file {}",
                reference.id
            )),
            Err(error) => failures.push(format!("file {}: {error}", reference.id)),
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; ").into())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let model = chat_model()?;
    let request = ModelRequest::new(
        model.reference().clone(),
        vec![Message::user("Reply with the word ready.")],
    );
    let manifest = norte::openai::batch::chat_manifest(
        &model,
        vec![BatchItem {
            id: ItemId::new("cookbook-item")?,
            request,
        }],
    )?;
    let service = batch_service()?;
    let files = norte::openai::OpenAiFiles::new(files_service()?)?;
    let batch = OpenAiBatch::try_new(service, None)?;
    let input = files
        .upload(
            FileUploadRequest::new(
                "norte-cookbook-batch.jsonl",
                MimeType::new("application/jsonl")?,
                FileSource::Bytes(Bytes::from(manifest)),
            )
            .with_purpose("batch"),
        )
        .await?;
    let mut job = batch
        .submit(BatchInput {
            file: input.reference.clone(),
            endpoint: BatchEndpoint::Chat,
        })
        .await?;
    println!(
        "submitted native batch {} phase={:?}",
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
        let cancelling = batch.cancel(&job.reference).await?;
        println!(
            "job is still nonterminal; cancellation requested, phase={:?}; retain input file {}",
            cancelling.phase, input.reference.id
        );
        return Ok(());
    }

    let processing = async {
        if let Some(output) = job.output.as_ref() {
            print_results(&files, output).await?;
        }
        if let Some(errors) = job.errors.as_ref() {
            print_results(&files, errors).await?;
        }
        Ok::<(), Box<dyn Error>>(())
    }
    .await;
    let cleanup = cleanup_files(
        &files,
        [
            job.output.clone(),
            job.errors.clone(),
            Some(input.reference.clone()),
        ],
    )
    .await;
    match (processing, cleanup) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(processing), Ok(())) => Err(processing),
        (Ok(()), Err(cleanup)) => Err(cleanup),
        (Err(processing), Err(cleanup)) => Err(format!(
            "result processing failed ({processing}); cleanup also failed ({cleanup})"
        )
        .into()),
    }
}
