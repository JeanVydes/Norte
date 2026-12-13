//! Provider Files through one neutral port, with each service configured by the host.
//!
//! ```sh
//! FILES_PROVIDER=openai OPENAI_API_KEY=... cargo run --manifest-path examples/cookbook/Cargo.toml --example files
//! FILES_PROVIDER=anthropic ANTHROPIC_API_KEY=... cargo run --manifest-path examples/cookbook/Cargo.toml --example files
//! FILES_PROVIDER=gemini GEMINI_API_KEY=... cargo run --manifest-path examples/cookbook/Cargo.toml --example files
//! ```
//!
//! The example uploads a small synthetic text file, inspects it, streams a
//! download without collecting it, then deletes the remote resource. Provider
//! capabilities still determine which operations the selected adapter offers.

use std::error::Error;

use bytes::Bytes;
use futures_util::StreamExt;
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::{
    FileListRequest, FileOperation, FileSource, FileUploadRequest, MimeType, ProviderFiles,
};

fn profile(provider: &str) -> Result<VendorProfile, Box<dyn Error>> {
    let mut builder = VendorProfile::builder()
        .provider(provider)
        .base_url(match provider {
            "openai" => "https://api.openai.com/v1",
            "anthropic" => "https://api.anthropic.com/v1",
            "google" => "https://generativelanguage.googleapis.com/v1beta",
            _ => return Err("FILES_PROVIDER must be openai, anthropic, or gemini".into()),
        });
    match provider {
        "openai" => {
            builder = builder
                .wire(norte::openai::WIRE_FILES)
                .endpoint(Endpoint::Files, "files")
                .auth(AuthScheme::bearer(std::env::var("OPENAI_API_KEY")?));
        }
        "anthropic" => {
            builder = builder
                .wire(norte::anthropic::WIRE_FILES)
                .endpoint(Endpoint::Files, "files")
                .header(
                    "anthropic-version",
                    norte::anthropic::files::FILES_API_VERSION,
                )
                .auth(AuthScheme::header(
                    "x-api-key",
                    std::env::var("ANTHROPIC_API_KEY")?,
                ));
        }
        "google" => {
            builder = builder
                .wire(norte::gemini::WIRE_FILES)
                .endpoint(Endpoint::Files, "files")
                .endpoint(Endpoint::Uploads, "upload/v1beta/files")
                .auth(AuthScheme::header(
                    "x-goog-api-key",
                    std::env::var("GEMINI_API_KEY")?,
                ));
        }
        _ => return Err("unsupported file provider".into()),
    }
    Ok(builder.build()?)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let selected = std::env::var("FILES_PROVIDER").unwrap_or_else(|_| "openai".into());
    let provider = match selected.as_str() {
        "openai" => "openai",
        "anthropic" => "anthropic",
        "gemini" => "google",
        _ => return Err("FILES_PROVIDER must be openai, anthropic, or gemini".into()),
    };
    let service = ServiceBinding::builder(profile(provider)?).build()?;
    let files: Box<dyn ProviderFiles> = match selected.as_str() {
        "openai" => Box::new(norte::openai::OpenAiFiles::new(service)?),
        "anthropic" => Box::new(norte::anthropic::AnthropicFiles::new(service)?),
        "gemini" => Box::new(norte::gemini::GeminiFiles::new(service)?),
        _ => return Err("unsupported file provider".into()),
    };

    let upload = FileUploadRequest::new(
        "norte-cookbook-note.txt",
        MimeType::new("text/plain")?,
        FileSource::Bytes(Bytes::from_static(
            b"Synthetic cookbook input. Marker: file-stream-check-7d2a.\n",
        )),
    );
    let metadata = files.upload(upload).await?;
    let reference = metadata.reference.clone();
    println!("uploaded id={}", reference.id);
    println!(
        "download supported: {}",
        files.capabilities().supports(FileOperation::Download)
    );

    let inspection = async {
        let stored = files.retrieve(&reference).await?;
        println!(
            "retrieved bytes={:?} mime={:?}",
            stored.size_bytes, stored.mime
        );
        let page = files.list(FileListRequest::new().with_limit(10)).await?;
        println!("first page contains {} file(s)", page.files.len());

        if files.capabilities().supports(FileOperation::Download) {
            let mut download = files.download(&reference).await?;
            let mut received = 0_u64;
            while let Some(chunk) = download.body.next().await {
                received = received.saturating_add(u64::try_from(chunk?.len())?);
            }
            println!("streamed {received} byte(s) without collecting the body");
        }
        Ok::<(), Box<dyn Error>>(())
    }
    .await;
    let deletion = files.delete(&reference).await;
    match (inspection, deletion) {
        (Ok(()), Ok(deletion)) if deletion.deleted => {
            println!("remote file deleted: {}", deletion.deleted);
        }
        (Ok(()), Ok(_)) => return Err("provider did not confirm remote file deletion".into()),
        (Ok(()), Err(error)) => return Err(error.into()),
        (Err(operation), Ok(_)) => return Err(operation),
        (Err(operation), Err(cleanup)) => {
            return Err(
                format!("operation failed ({operation}); cleanup also failed ({cleanup})").into(),
            );
        }
    }
    Ok(())
}
