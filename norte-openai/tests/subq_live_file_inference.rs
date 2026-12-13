//! Upload a synthetic document and use that file as a real `SubQ` Responses input.
//!
//! Run with `cargo test -p norte-openai --test subq_live_file_inference -- --ignored --nocapture`.

use std::{error::Error, time::Duration};

use futures_util::StreamExt;
use norte_core::{
    FileSource, FileUploadRequest, MediaFile, MediaKind, MediaPart, MediaSource, Message, MimeType,
    Model, ModelRequest, Part, ProviderFiles, Role, StreamAccumulator, StreamEvent, StreamLimits,
};
use norte_http::{HttpClient, ServiceBinding};
use norte_openai::files::OpenAiFiles;
use norte_openai::{OpenAiResponses, ResponsesOptions, WIRE_FILES, WIRE_RESPONSES};

#[path = "support/subq_live.rs"]
mod subq_live_support;

use subq_live_support::{model_binding, subq_profile, subq_reference};

const DOCUMENT: &[u8] = b"Norte SDK synthetic document.\nDOCUMENT_FACT=teal-731\n";

#[tokio::test]
#[ignore = "authorized SubQ file inference; uploads and deletes one synthetic file"]
async fn subq_uploaded_text_file_is_used_as_responses_inference_input() -> Result<(), Box<dyn Error>>
{
    let files_profile = subq_profile(WIRE_FILES)?;
    let files = OpenAiFiles::new(ServiceBinding::builder(files_profile).build()?)?;
    let uploaded = files
        .upload(
            FileUploadRequest::new(
                "norte-synthetic-inference.txt",
                MimeType::new("text/plain")?,
                FileSource::Bytes(bytes::Bytes::from_static(DOCUMENT)),
            )
            .with_purpose("assistants"),
        )
        .await?;

    let inference = infer_from_file(&files, &uploaded.reference).await;
    let deletion = files.delete(&uploaded.reference).await;
    let deleted = deletion.is_ok_and(|result| result.deleted);
    if !deleted {
        return Err("failed to delete the synthetic SubQ file after inference".into());
    }
    inference?;
    Ok(())
}

#[allow(
    clippy::too_many_lines,
    reason = "the live fixture covers upload, inference, and cleanup as one lifecycle"
)]
async fn infer_from_file(
    files: &OpenAiFiles,
    reference: &norte_core::ProviderFileRef,
) -> Result<(), Box<dyn Error>> {
    let mut metadata = files.retrieve(reference).await?;
    for _ in 0..10 {
        match metadata.state {
            Some(norte_core::FileState::Ready) => break,
            Some(norte_core::FileState::Failed | norte_core::FileState::Expired) => {
                return Err("SubQ did not finish processing the synthetic document".into());
            }
            _ => {
                tokio::time::sleep(Duration::from_secs(2)).await;
                metadata = files.retrieve(reference).await?;
            }
        }
    }
    if metadata.state != Some(norte_core::FileState::Ready) {
        return Err("SubQ synthetic document did not become ready within 20 seconds".into());
    }

    #[allow(
        clippy::expect_used,
        reason = "the fixed live fixture capabilities are validated constants"
    )]
    let capabilities = norte_core::GenerationCapabilities::builder()
        .input(norte_core::Modality::Text)
        .input(norte_core::Modality::Document)
        .output(norte_core::Modality::Text)
        .max_context(subq_live_support::CONTEXT_LIMIT)
        .reasoning(
            norte_core::Reasoning::builder()
                .supported(true)
                .effort(norte_core::ReasoningEffort::Low)
                .build()
                .expect("valid reasoning capabilities"),
        )
        .build()
        .expect("valid generation capabilities");
    let profile = subq_profile(WIRE_RESPONSES)?;
    let cleanup_profile = profile.clone();
    let model = OpenAiResponses::new(model_binding(subq_reference()?, profile)?, capabilities)?;
    let media = MediaPart::new(
        MediaKind::Document,
        MediaSource::ProviderFile(MediaFile {
            reference: reference.clone(),
            expires_at: metadata.expires_at,
            blob: None,
        }),
        MimeType::new("text/plain")?,
    );
    let message = Message::new(
        Role::User,
        vec![
            Part::text("Read the attached document. Return the exact DOCUMENT_FACT value only."),
            Part::Media(media),
        ],
    );
    let mut request = ModelRequest::new(model.reference().clone(), vec![message]);
    request.params.max_output_tokens = Some(512);
    request.reasoning = norte_core::ReasoningRequest::Effort(norte_core::ReasoningEffort::Low);

    let mut stream = model
        .stream_with_options(
            request,
            ResponsesOptions {
                store: false,
                ..ResponsesOptions::default()
            },
        )
        .await?;
    let mut conversation = None;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    let streamed = async {
        while let Some(event) = stream.next().await {
            let event = event?;
            if let StreamEvent::ResponseMetadata {
                provider_conversation_id: Some(id),
                ..
            } = &event
            {
                conversation = Some(id.clone());
            }
            accumulator.apply(event)?;
        }
        let result = accumulator.finish()?;
        let text = Message::new(Role::Assistant, result.parts).text();
        Ok::<_, Box<dyn Error>>((result.usage, text))
    }
    .await;
    let cleanup = delete_conversation(&cleanup_profile, conversation.as_deref()).await;
    if cleanup.is_err() {
        return Err("failed to delete the synthetic SubQ inference conversation".into());
    }
    let (usage, text) = streamed?;
    if !text.contains("teal-731") {
        return Err("SubQ Responses did not retrieve the marker from the uploaded file".into());
    }
    println!(
        "SUBQ_EVIDENCE {{\"operation\":\"uploaded_file_inference\",\"wire\":\"openai.responses\",\"purpose\":\"assistants\",\"document_bytes\":{},\"input_tokens\":{},\"output_tokens\":{},\"marker_verified\":true,\"conversation_cleanup\":\"verified\",\"file_cleanup\":\"verified_after_inference\"}}",
        DOCUMENT.len(),
        usage.input_tokens.unwrap_or_default(),
        usage.output_tokens.unwrap_or_default(),
    );
    Ok(())
}

async fn delete_conversation(
    profile: &norte_http::VendorProfile,
    id: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let Some(id) = id else { return Ok(()) };
    let client = HttpClient::new()?;
    client
        .send_json(norte_http::HttpRequest::on(
            profile,
            norte_http::HttpMethod::Delete,
            &format!("conversations/{id}"),
        )?)
        .await?;
    Ok(())
}
