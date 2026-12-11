//! Opt-in live conformance probes for the documented `SubQ` Chat-compatible wire.
//!
//! Run with `cargo test -p norte-openai --test subq_live -- --ignored --nocapture`.
//! The test reads the locally authorized credential and emits only sanitized
//! outcome and usage data.

use std::{error::Error, fs};

use futures_util::StreamExt;
use norte_core::{
    Capabilities, FileListRequest, FileSource, FileUploadRequest, Message, MimeType, Modality,
    Model, ModelId, ModelRef, ModelRequest, ProviderFiles, ProviderId, StreamAccumulator,
    StreamLimits,
};
use norte_http::{
    AuthScheme, Endpoint, HttpClient, HttpMethod, HttpRequest, VendorProfile, WireAdapter,
};
use norte_openai::files::OpenAiFiles;
use norte_openai::{OpenAiChat, OpenAiResponses, ResponsesOptions, WIRE_CHAT, WIRE_RESPONSES};
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;

fn subq_key() -> Result<String, Box<dyn Error>> {
    let secrets: Value =
        serde_json::from_slice(&fs::read("/home/jean/.config/norte-code/secrets.json")?)?;
    secrets
        .get("subq")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "SubQ credential is missing".into())
}

#[tokio::test]
#[ignore = "authorized live SubQ request; creates and deletes a synthetic file"]
async fn subq_files_upload_list_retrieve_delete_matches_native_contract()
-> Result<(), Box<dyn Error>> {
    let provider = ProviderId::new("subq")?;
    let profile = VendorProfile::new(provider, WIRE_CHAT.parse()?, "https://api.subq.ai/v1")?
        .with_auth(AuthScheme::bearer(subq_key()?));
    let client = Arc::new(HttpClient::new()?);
    let files = OpenAiFiles::new(profile, client);
    let upload = files
        .upload(
            FileUploadRequest::new(
                "norte-synthetic.txt",
                MimeType::new("text/plain")?,
                FileSource::Bytes(bytes::Bytes::from_static(
                    b"Norte synthetic SDK file lifecycle probe.\n",
                )),
            )
            .with_purpose("assistants"),
        )
        .await?;

    let lifecycle = async {
        let listed = files
            .list(FileListRequest::new().with_purpose("assistants"))
            .await?;
        if !listed
            .files
            .iter()
            .any(|file| file.reference == upload.reference)
        {
            return Err("SubQ Files list omitted the uploaded synthetic file".into());
        }
        let retrieved = files.retrieve(&upload.reference).await?;
        if retrieved.reference != upload.reference
            || retrieved.size_bytes != upload.size_bytes
            || retrieved.state != Some(norte_core::FileState::Ready)
        {
            return Err("SubQ Files retrieve did not match the uploaded file metadata".into());
        }
        Ok::<(), Box<dyn Error>>(())
    }
    .await;

    let deleted = files.delete(&upload.reference).await;
    if !deleted.is_ok_and(|result| result.deleted) {
        return Err("failed to delete the synthetic SubQ file".into());
    }
    lifecycle?;
    println!(
        "classification=VERIFIED wire=openai.files purpose=assistants bytes={} list=verified retrieve=verified delete=verified",
        upload.size_bytes.unwrap_or_default(),
    );
    Ok(())
}

#[tokio::test]
#[ignore = "authorized live SubQ request; consumes provider quota"]
async fn subq_chat_stream_matches_native_text_usage_and_finish() -> Result<(), Box<dyn Error>> {
    let provider: ProviderId = "subq".parse()?;
    let model_id: ModelId = "subq-savant-1.4".parse()?;
    let reference = ModelRef::new(provider.clone(), model_id);
    let profile = VendorProfile::new(provider, WIRE_CHAT.parse()?, "https://api.subq.ai/v1")?
        .with_endpoint(Endpoint::Inference, "chat/completions")
        .with_auth(AuthScheme::bearer(subq_key()?));
    let capabilities = Capabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build();
    let model = OpenAiChat::new(reference.clone(), profile, capabilities)?;
    let request = ModelRequest::new(
        reference,
        vec![Message::user("Reply with exactly the word BLUE.")],
    );
    let mut stream = model.stream(request).await?;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    while let Some(event) = stream.next().await {
        accumulator.apply(event?)?;
    }
    let result = accumulator.finish()?;
    let answer = Message::new(norte_core::Role::Assistant, result.parts);
    if answer.text() != "BLUE" {
        return Err("SubQ Chat returned a non-matching or incomplete visible answer".into());
    }
    if result.finish_reason.is_none() {
        return Err("SubQ Chat stream ended without a neutral finish reason".into());
    }
    println!(
        "classification=VERIFIED wire=openai.chat model=subq-savant-1.4 answer=BLUE finish={:?} input_tokens={:?} output_tokens={:?} total_tokens={:?}",
        result.finish_reason,
        result.usage.input_tokens,
        result.usage.output_tokens,
        result.usage.total_tokens(),
    );
    Ok(())
}

#[tokio::test]
#[ignore = "authorized live SubQ request; consumes provider quota"]
async fn subq_responses_stateless_stream_matches_native_text_usage_and_finish()
-> Result<(), Box<dyn Error>> {
    let provider: ProviderId = "subq".parse()?;
    let model_id: ModelId = "subq-savant-1.4".parse()?;
    let reference = ModelRef::new(provider.clone(), model_id);
    let profile = VendorProfile::new(provider, WIRE_RESPONSES.parse()?, "https://api.subq.ai/v1")?
        .with_endpoint(Endpoint::Responses, "responses")
        .with_auth(AuthScheme::bearer(subq_key()?));
    let capabilities = Capabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build();
    let model = OpenAiResponses::new(reference.clone(), profile.clone(), capabilities)?;
    let request = ModelRequest::new(
        reference,
        vec![Message::user("Reply with exactly the word BLUE.")],
    );
    let mut stream = model
        .stream_with_options(request, ResponsesOptions::default())
        .await?;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    let mut conversation_id = None;
    while let Some(event) = stream.next().await {
        let event = event?;
        if let norte_core::StreamEvent::ResponseMetadata {
            provider_conversation_id: Some(id),
            ..
        } = &event
        {
            conversation_id = Some(id.clone());
        }
        accumulator.apply(event)?;
    }
    let result = accumulator.finish()?;
    let answer = Message::new(norte_core::Role::Assistant, result.parts);
    let conversation_id = conversation_id
        .ok_or("SubQ Responses stream omitted its persistent conversation resource id")?;
    let client = HttpClient::new()?;
    let removed = client
        .send_json(HttpRequest::on(
            &profile,
            HttpMethod::Delete,
            &format!("conversations/{conversation_id}"),
        )?)
        .await;
    if removed.is_err() {
        return Err("failed to delete the conversation created by this test".into());
    }
    if answer.text() != "BLUE" {
        return Err("SubQ Responses returned a non-matching or incomplete visible answer".into());
    }
    if result.finish_reason.is_none() {
        return Err("SubQ Responses stream ended without a neutral finish reason".into());
    }
    println!(
        "classification=VERIFIED wire=openai.responses model=subq-savant-1.4 answer=BLUE finish={:?} input_tokens={:?} output_tokens={:?} total_tokens={:?}",
        result.finish_reason,
        result.usage.input_tokens,
        result.usage.output_tokens,
        result.usage.total_tokens(),
    );
    Ok(())
}

#[tokio::test]
#[ignore = "authorized live SubQ request; creates and deletes a synthetic conversation"]
async fn subq_responses_continuation_uses_and_cleans_its_owned_conversation()
-> Result<(), Box<dyn Error>> {
    let provider: ProviderId = "subq".parse()?;
    let model_id: ModelId = "subq-savant-1.4".parse()?;
    let reference = ModelRef::new(provider.clone(), model_id);
    let profile = VendorProfile::new(provider, WIRE_RESPONSES.parse()?, "https://api.subq.ai/v1")?
        .with_endpoint(Endpoint::Responses, "responses")
        .with_auth(AuthScheme::bearer(subq_key()?));
    let capabilities = Capabilities::builder()
        .input(Modality::Text)
        .output(Modality::Text)
        .build();
    let model = OpenAiResponses::new(reference.clone(), profile.clone(), capabilities)?;
    let client = HttpClient::new()?;
    let created = client
        .send_json(HttpRequest::post_json(
            &profile,
            "conversations",
            &json!({}),
        )?)
        .await?;
    let conversation = created
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| id.starts_with("conv_") && id.len() < 160)
        .ok_or("SubQ returned no safe conversation identifier")?
        .to_owned();

    let continued = async {
        let request = ModelRequest::new(
            reference,
            vec![Message::user("Repeat the single word BLUE.")],
        );
        let options = ResponsesOptions {
            continuation: Some(norte_openai::ResponsesContinuation::Conversation(&conversation)),
            ..ResponsesOptions::default()
        };
        let mut stream = model.stream_with_options(request, options).await?;
        let mut accumulator = StreamAccumulator::new(StreamLimits::default());
        while let Some(event) = stream.next().await {
            accumulator.apply(event?)?;
        }
        let result = accumulator.finish()?;
        let answer = Message::new(norte_core::Role::Assistant, result.parts);
        if answer.text() != "BLUE" || result.finish_reason.is_none() {
            return Err("SubQ conversation continuation was not a complete BLUE answer".into());
        }
        println!(
            "classification=VERIFIED wire=openai.responses continuation=conversation cleanup=required input_tokens={:?} output_tokens={:?} total_tokens={:?}",
            result.usage.input_tokens,
            result.usage.output_tokens,
            result.usage.total_tokens(),
        );
        Ok::<(), Box<dyn Error>>(())
    }
    .await;

    let removed = client
        .send_json(HttpRequest::on(
            &profile,
            HttpMethod::Delete,
            &format!("conversations/{conversation}"),
        )?)
        .await;
    if removed.is_err() {
        return Err("failed to delete the conversation created by this test".into());
    }
    continued?;
    Ok(())
}
