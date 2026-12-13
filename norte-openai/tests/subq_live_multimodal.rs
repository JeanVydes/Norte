//! Opt-in inline image input probe for `SubQ` Savant through Norte Responses.

use std::error::Error;

use futures_util::StreamExt;
use norte_core::{
    MediaKind, MediaPart, MediaSource, Message, MimeType, Model, ModelRequest, Part,
    StreamAccumulator, StreamEvent, StreamLimits,
};
use norte_http::{HttpClient, HttpMethod, HttpRequest};
use norte_openai::{OpenAiResponses, ResponsesOptions, WIRE_RESPONSES};

#[path = "support/subq_live.rs"]
mod subq_live_support;

use subq_live_support::{model_binding, subq_profile, subq_reference};

const BLUE_PNG: &[u8] = include_bytes!("fixtures/subq-blue-square.png");

#[tokio::test]
#[ignore = "authorized SubQ image inference; synthetic input and conversation cleanup"]
async fn subq_responses_reads_an_inline_png_image() -> Result<(), Box<dyn Error>> {
    let profile = subq_profile(WIRE_RESPONSES)?;
    let model = OpenAiResponses::new(
        model_binding(subq_reference()?, profile.clone())?,
        image_capabilities(),
    )?;
    let mut request = ModelRequest::new(
        model.reference().clone(),
        vec![Message::new(
            norte_core::Role::User,
            vec![
                Part::text("What is the dominant color of the square? Reply with exactly BLUE."),
                Part::Media(MediaPart::new(
                    MediaKind::Image,
                    MediaSource::Inline(BLUE_PNG.to_vec()),
                    MimeType::new("image/png")?,
                )),
            ],
        )],
    );
    request.params.max_output_tokens = Some(256);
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
        accumulator.finish()
    }
    .await;
    let cleanup = delete_conversation(&profile, conversation.as_deref()).await;
    if cleanup.is_err() {
        return Err("failed to delete the synthetic SubQ image conversation".into());
    }
    let result = streamed?;
    let usage = result.usage;
    let text = Message::new(norte_core::Role::Assistant, result.parts).text();
    if !text.to_ascii_uppercase().contains("BLUE") {
        return Err("SubQ did not identify the synthetic blue image".into());
    }
    println!(
        "SUBQ_EVIDENCE {{\"operation\":\"inline_image_input\",\"wire\":\"openai.responses\",\"mime\":\"image/png\",\"image_bytes\":{},\"input_tokens\":{},\"output_tokens\":{},\"answer_verified\":true,\"conversation_cleanup\":\"verified\"}}",
        BLUE_PNG.len(),
        usage.input_tokens.unwrap_or_default(),
        usage.output_tokens.unwrap_or_default(),
    );
    Ok(())
}

#[allow(
    clippy::expect_used,
    reason = "the fixed live fixture capabilities are validated constants"
)]
fn image_capabilities() -> norte_core::GenerationCapabilities {
    norte_core::GenerationCapabilities::builder()
        .input(norte_core::Modality::Text)
        .input(norte_core::Modality::Image)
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
        .expect("valid generation capabilities")
}

async fn delete_conversation(
    profile: &norte_http::VendorProfile,
    id: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let Some(id) = id else { return Ok(()) };
    HttpClient::new()?
        .send_json(HttpRequest::on(
            profile,
            HttpMethod::Delete,
            &format!("conversations/{id}"),
        )?)
        .await?;
    Ok(())
}
