//! SDK side of a matched raw-protocol Chat/Responses comparison.
//!
//! Raw requests are issued by `scripts/subq_raw_differential.py` with the same
//! prompt and generation defaults. This test exercises Norte's streaming paths.

use std::error::Error;

use futures_util::StreamExt;
use norte_core::{Message, Model, ModelRequest, StreamAccumulator, StreamEvent, StreamLimits};
use norte_http::{HttpClient, HttpMethod, HttpRequest};
use norte_openai::{OpenAiChat, OpenAiResponses, ResponsesOptions, WIRE_CHAT, WIRE_RESPONSES};

#[path = "support/subq_live.rs"]
mod subq_live_support;

use subq_live_support::{model_binding, reasoning_capabilities, subq_profile, subq_reference};

const PROMPT: &str = "Reply with exactly the word BLUE.";

#[tokio::test]
#[ignore = "authorized matched raw-vs-SDK Chat differential"]
async fn subq_sdk_chat_matches_raw_json_contract() -> Result<(), Box<dyn Error>> {
    let reference = subq_reference()?;
    let chat = OpenAiChat::new(
        model_binding(reference.clone(), subq_profile(WIRE_CHAT)?)?,
        reasoning_capabilities(),
    )?;
    let chat = run_chat(&chat, reference.clone()).await?;
    if chat.text != "BLUE" {
        return Err("Norte Chat did not return the exact synthetic differential answer".into());
    }
    println!(
        "SUBQ_EVIDENCE {{\"case\":\"sdk-chat-stream\",\"prompt_bytes\":{},\"input_tokens\":{},\"output_tokens\":{},\"finish_observed\":{},\"answer_verified\":true}}",
        PROMPT.len(),
        chat.input_tokens,
        chat.output_tokens,
        chat.finish_observed,
    );
    Ok(())
}

#[tokio::test]
#[ignore = "authorized matched raw-vs-SDK Responses differential"]
async fn subq_sdk_responses_matches_raw_json_contract() -> Result<(), Box<dyn Error>> {
    let reference = subq_reference()?;
    let responses_profile = subq_profile(WIRE_RESPONSES)?;
    let responses = OpenAiResponses::new(
        model_binding(reference.clone(), responses_profile.clone())?,
        reasoning_capabilities(),
    )?;
    let (response, cleanup) = run_responses(&responses, &responses_profile, reference).await;
    if cleanup.is_err() {
        return Err("failed to delete the SDK Responses differential conversation".into());
    }
    let response = response?;
    if response.text != "BLUE" {
        return Err(
            "Norte Responses did not return the exact synthetic differential answer".into(),
        );
    }
    println!(
        "SUBQ_EVIDENCE {{\"case\":\"sdk-responses-stream-store-false\",\"prompt_bytes\":{},\"input_tokens\":{},\"output_tokens\":{},\"finish_observed\":{},\"answer_verified\":true,\"conversation_cleanup\":\"verified\"}}",
        PROMPT.len(),
        response.input_tokens,
        response.output_tokens,
        response.finish_observed,
    );
    Ok(())
}

async fn run_chat(
    model: &OpenAiChat,
    reference: norte_core::ModelRef,
) -> Result<Turn, Box<dyn Error>> {
    let mut request = ModelRequest::new(reference, vec![Message::user(PROMPT)]);
    request.params.max_output_tokens = Some(256);
    let mut stream = model.stream(request).await?;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    while let Some(event) = stream.next().await {
        match event? {
            StreamEvent::Continuity { index, fragment } => {
                accumulator.merge_continuity(index, fragment, Model::continuity(model))?;
            }
            other => {
                accumulator.apply(other)?;
            }
        }
    }
    let result = accumulator.finish()?;
    Ok(Turn {
        text: Message::new(norte_core::Role::Assistant, result.parts).text(),
        input_tokens: result.usage.input_tokens.unwrap_or_default(),
        output_tokens: result.usage.output_tokens.unwrap_or_default(),
        finish_observed: result.finish_reason.is_some(),
    })
}

async fn run_responses(
    model: &OpenAiResponses,
    profile: &norte_http::VendorProfile,
    reference: norte_core::ModelRef,
) -> (Result<Turn, Box<dyn Error>>, Result<(), Box<dyn Error>>) {
    let mut request = ModelRequest::new(reference, vec![Message::user(PROMPT)]);
    request.params.max_output_tokens = Some(256);
    let mut stream = match model
        .stream_with_options(
            request,
            ResponsesOptions {
                store: false,
                ..ResponsesOptions::default()
            },
        )
        .await
    {
        Ok(stream) => stream,
        Err(error) => return (Err(error.into()), Ok(())),
    };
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
            match event {
                StreamEvent::Continuity { index, fragment } => {
                    accumulator.merge_continuity(index, fragment, Model::continuity(model))?;
                }
                other => {
                    accumulator.apply(other)?;
                }
            }
        }
        let result = accumulator.finish()?;
        Ok::<_, norte_core::Error>(Turn {
            text: Message::new(norte_core::Role::Assistant, result.parts).text(),
            input_tokens: result.usage.input_tokens.unwrap_or_default(),
            output_tokens: result.usage.output_tokens.unwrap_or_default(),
            finish_observed: result.finish_reason.is_some(),
        })
    }
    .await
    .map_err(|error| Box::new(error) as Box<dyn Error>);
    let cleanup = delete_conversation(profile, conversation.as_deref()).await;
    (streamed, cleanup)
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

struct Turn {
    text: String,
    input_tokens: u64,
    output_tokens: u64,
    finish_observed: bool,
}
