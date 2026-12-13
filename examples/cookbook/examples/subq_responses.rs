//! SubQ Responses continuation through the OpenAI Responses wire.
//!
//! Set `SUBQ_API_KEY` and `SUBQ_MODEL`, then run:
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example subq_responses
//! ```
//!
//! The request leaves `store` false, but that alone is not a promise that the
//! provider keeps no conversation resource. This recipe records each safe
//! conversation id returned by the provider and deletes it after the turns.

use std::{env, error::Error};

use futures_util::StreamExt;
use norte::http::{AuthScheme, Endpoint, HttpMethod, HttpRequest, ServiceBinding, VendorProfile};
use norte::openai::{OpenAiResponses, ResponsesContinuation, ResponsesOptions, WIRE_RESPONSES};
use norte::{
    GenerationCapabilities, Message, Modality, Model, ModelRequest, StreamAccumulator, StreamEvent,
    StreamLimits,
};

const BASE_URL: &str = "https://api.subq.ai/v1";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let profile = VendorProfile::builder()
        .provider("subq")
        .wire(WIRE_RESPONSES)
        .base_url(BASE_URL)
        .endpoint(Endpoint::Responses, "responses")
        .auth(AuthScheme::bearer(env::var("SUBQ_API_KEY")?))
        .build()?;
    let model = OpenAiResponses::new(
        ServiceBinding::builder(profile)
            .build()?
            .bind_model(env::var("SUBQ_MODEL")?)?,
        GenerationCapabilities::builder()
            .input(Modality::Text)
            .output(Modality::Text)
            .build()?,
    )?;

    let mut conversations = Vec::new();
    let first = run_turn(
        &model,
        "Remember the synthetic code word LILAC.",
        None,
        &mut conversations,
    )
    .await;
    let second = match &first {
        Ok(response_id) => {
            run_turn(
                &model,
                "What was the synthetic code word? Reply with only the word.",
                Some(response_id),
                &mut conversations,
            )
            .await
        }
        Err(_) => Err("first Responses turn failed".into()),
    };
    let cleanup = delete_conversations(&model, &conversations).await;

    let generation = match (first, second) {
        (Ok(_), Ok(_)) => Ok(()),
        (Err(error), _) => Err(error),
        (_, Err(error)) => Err(error),
    };
    match (generation, cleanup) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(error),
        (Ok(()), Err(_)) => Err("SubQ generation completed but conversation cleanup failed".into()),
        (Err(_), Err(_)) => Err("SubQ generation and conversation cleanup failed".into()),
    }
}

async fn run_turn(
    model: &OpenAiResponses,
    prompt: &str,
    previous_response_id: Option<&str>,
    conversations: &mut Vec<String>,
) -> std::result::Result<String, Box<dyn Error>> {
    let request = ModelRequest::new(model.reference().clone(), vec![Message::user(prompt)]);
    let options = ResponsesOptions {
        store: false,
        continuation: previous_response_id.map(ResponsesContinuation::PreviousResponseId),
        ..ResponsesOptions::default()
    };
    let mut stream = model.stream_with_options(request, options).await?;
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    let mut response_id = None;
    let mut unsafe_conversation_id = false;

    while let Some(event) = stream.next().await {
        let event = event?;
        if let StreamEvent::ResponseMetadata {
            provider_response_id,
            provider_conversation_id,
            ..
        } = &event
        {
            if provider_response_id.is_some() {
                response_id.clone_from(provider_response_id);
            }
            if let Some(id) = provider_conversation_id {
                if safe_conversation_id(id) {
                    if !conversations.iter().any(|seen| seen == id) {
                        conversations.push(id.clone());
                    }
                } else {
                    unsafe_conversation_id = true;
                }
            }
        }
        if let StreamEvent::TextDelta { text, .. } = &event {
            print!("{text}");
        }
        match event {
            StreamEvent::Continuity { index, fragment } => {
                accumulator.merge_continuity(index, fragment, model.continuity())?;
            }
            other => {
                accumulator.apply(other)?;
            }
        }
    }

    if unsafe_conversation_id {
        return Err("provider returned a conversation id unsafe for cleanup routing".into());
    }
    let answer = accumulator.finish()?;
    let finish_reason = answer
        .finish_reason
        .as_ref()
        .ok_or("Responses stream ended without a Finish event")?;
    println!(
        "\nfinish reason: {finish_reason:?}; usage: {:?}; parts: {}",
        answer.usage,
        answer.parts.len()
    );
    let response_id = response_id.ok_or("provider omitted the response id needed to continue")?;
    Ok(response_id)
}

fn safe_conversation_id(id: &str) -> bool {
    id.starts_with("conv_")
        && id.len() < 160
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

async fn delete_conversations(
    model: &OpenAiResponses,
    ids: &[String],
) -> std::result::Result<(), Box<dyn Error>> {
    for id in ids {
        let path = format!("conversations/{id}");
        let request = HttpRequest::on(model.profile(), HttpMethod::Delete, &path)?;
        let response = model.transport().send(request).await?;
        norte::http::ported::check_status(response).await?;
    }
    Ok(())
}
