//! Live continuation and equivalent growing-history checks for `SubQ`.
//!
//! Run once, sequentially, with `cargo test -p norte-openai --test
//! subq_live_continuity -- --ignored --nocapture`. The test is intentionally
//! small-context; the separate large-context campaign owns the input quota.

use std::error::Error;

use futures_util::StreamExt;
use norte_core::{
    Message, Model, ModelRequest, Role, StreamAccumulator, StreamEvent, StreamLimits,
};
use norte_http::{HttpClient, HttpRequest};
use norte_openai::{
    OpenAiChat, OpenAiResponses, ResponsesContinuation, ResponsesOptions, WIRE_CHAT, WIRE_RESPONSES,
};
use serde_json::Value;

#[path = "support/subq_live.rs"]
mod subq_live_support;

use subq_live_support::{model_binding, reasoning_capabilities, subq_profile, subq_reference};

#[path = "support/subq_continuity.rs"]
mod continuity_support;

use continuity_support::{Turn, delete_conversations, safe_conversation_id, track_conversation};

#[tokio::test]
#[ignore = "authorized sequential SubQ calls; creates and deletes one synthetic conversation"]
async fn subq_continuity_and_equivalent_growing_histories() -> Result<(), Box<dyn Error>> {
    let reference = subq_reference()?;
    let chat_profile = subq_profile(WIRE_CHAT)?;
    let responses_profile = subq_profile(WIRE_RESPONSES)?;
    let chat = OpenAiChat::new(
        model_binding(reference.clone(), chat_profile)?,
        reasoning_capabilities(),
    )?;
    let responses = OpenAiResponses::new(
        model_binding(reference.clone(), responses_profile.clone())?,
        reasoning_capabilities(),
    )?;
    let client = HttpClient::new()?;

    let mut cleanup_ids = Vec::new();
    let work = async {
        verify_previous_response_id(&responses, &mut cleanup_ids).await?;
        compare_growing_histories(
            &chat,
            &responses,
            &responses_profile,
            &client,
            &mut cleanup_ids,
        )
        .await?;
        Ok::<(), Box<dyn Error>>(())
    }
    .await;

    let cleanup = delete_conversations(&responses_profile, &cleanup_ids).await;
    match (work, cleanup) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(_), Err(_)) => {
            Err("SubQ continuity check failed and synthetic conversation cleanup failed".into())
        }
        (Err(_), Ok(())) => Err("SubQ continuity or growing-history check failed".into()),
        (Ok(()), Err(_)) => Err("failed to delete the synthetic SubQ conversation".into()),
    }
}

async fn verify_previous_response_id(
    model: &OpenAiResponses,
    cleanup_ids: &mut Vec<String>,
) -> Result<(), Box<dyn Error>> {
    let mut previous_id: Option<String> = None;
    for (turn, prompt, expected) in [
        (1, "Remember this synthetic color: amber.", "amber"),
        (2, "Remember this synthetic number: 2718.", "2718"),
        (
            3,
            "Return the remembered color and number as `amber 2718`.",
            "amber 2718",
        ),
    ] {
        let messages = vec![Message::user(prompt)];
        let continuation = previous_id
            .as_deref()
            .map(ResponsesContinuation::PreviousResponseId);
        let response = responses_turn(model, messages, continuation, cleanup_ids).await?;
        let id = response
            .response_id
            .ok_or("SubQ Responses omitted response id required by previous_response_id")?;
        if !response.text.to_lowercase().contains(expected) {
            return Err(
                "previous_response_id continuation did not retain the requested synthetic fact"
                    .into(),
            );
        }
        println!(
            "SUBQ_EVIDENCE {{\"experiment\":\"previous_response_id\",\"turn\":{turn},\"input_tokens\":{},\"output_tokens\":{},\"reasoning_tokens\":{},\"visible_text_bytes\":{},\"response_id_observed\":true,\"fact_verified\":true}}",
            response.usage.input_tokens.unwrap_or_default(),
            response.usage.output_tokens.unwrap_or_default(),
            response.usage.reasoning_tokens.unwrap_or_default(),
            response.text.len(),
        );
        previous_id = Some(id);
    }
    Ok(())
}

async fn compare_growing_histories(
    chat: &OpenAiChat,
    responses: &OpenAiResponses,
    profile: &norte_http::VendorProfile,
    client: &HttpClient,
    cleanup_ids: &mut Vec<String>,
) -> Result<(), Box<dyn Error>> {
    let created = client
        .send_json(HttpRequest::post_json(
            profile,
            "conversations",
            &serde_json::json!({}),
        )?)
        .await?;
    let conversation = created
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| id.starts_with("conv_") && id.len() < 160)
        .ok_or("SubQ returned an invalid synthetic conversation id")?
        .to_owned();
    track_conversation(cleanup_ids, &conversation);

    let mut chat_history = Vec::new();
    let mut responses_history = Vec::new();
    for (turn, user, check) in [
        (
            1,
            "Remember exact pair FACT_A=amber. Reply with exactly FACT_A=amber.",
            Some("FACT_A=amber"),
        ),
        (
            2,
            "Remember exact pair FACT_B=cobalt. Reply with exactly FACT_B=cobalt.",
            Some("FACT_B=cobalt"),
        ),
        (
            3,
            "Recall both recorded facts. Return exactly FACT_A=amber and FACT_B=cobalt.",
            Some("FACT_B=cobalt"),
        ),
    ] {
        chat_history.push(Message::user(user));
        responses_history.push(Message::user(user));

        let chat_result = chat_turn(chat, chat_history.clone()).await?;
        let response_result =
            responses_turn(responses, responses_history.clone(), None, cleanup_ids).await?;
        let conversation_result = responses_turn(
            responses,
            vec![Message::user(user)],
            Some(ResponsesContinuation::Conversation(&conversation)),
            cleanup_ids,
        )
        .await?;

        let expected_current = check.unwrap_or_default();
        let current_verified = [
            chat_result.text.contains(expected_current),
            response_result.text.contains(expected_current),
            conversation_result.text.contains(expected_current),
        ];
        if current_verified.iter().any(|verified| !verified) {
            println!(
                "SUBQ_EVIDENCE {{\"experiment\":\"growing_histories\",\"turn\":{turn},\"chat_current_fact_verified\":{},\"responses_stateless_current_fact_verified\":{},\"responses_conversation_current_fact_verified\":{},\"classification\":\"incomplete_current_fact\"}}",
                current_verified[0], current_verified[1], current_verified[2],
            );
            return Err("a growing-history arm missed the current synthetic fact".into());
        }
        for text in [
            chat_result.text.as_str(),
            response_result.text.as_str(),
            conversation_result.text.as_str(),
        ] {
            if turn == 3 && (!text.contains("FACT_A=amber") || !text.contains("FACT_B=cobalt")) {
                return Err("a growing-history arm failed to recall both synthetic facts".into());
            }
        }

        println!(
            "SUBQ_EVIDENCE {{\"experiment\":\"growing_histories\",\"turn\":{turn},\"chat_input_tokens\":{},\"chat_reasoning_tokens\":{},\"responses_stateless_input_tokens\":{},\"responses_stateless_reasoning_tokens\":{},\"responses_conversation_input_tokens\":{},\"responses_conversation_reasoning_tokens\":{},\"chat_text_bytes\":{},\"responses_stateless_text_bytes\":{},\"responses_conversation_text_bytes\":{},\"all_arms_verified\":true}}",
            chat_result.usage.input_tokens.unwrap_or_default(),
            chat_result.usage.reasoning_tokens.unwrap_or_default(),
            response_result.usage.input_tokens.unwrap_or_default(),
            response_result.usage.reasoning_tokens.unwrap_or_default(),
            conversation_result.usage.input_tokens.unwrap_or_default(),
            conversation_result
                .usage
                .reasoning_tokens
                .unwrap_or_default(),
            chat_result.text.len(),
            response_result.text.len(),
            conversation_result.text.len(),
        );

        let assistant = Message::new(
            Role::Assistant,
            vec![norte_core::Part::text(chat_result.text)],
        );
        chat_history.push(assistant.clone());
        responses_history.push(assistant);
    }
    Ok(())
}

async fn chat_turn(model: &OpenAiChat, messages: Vec<Message>) -> Result<Turn, Box<dyn Error>> {
    let mut request = ModelRequest::new(model.reference().clone(), messages);
    request.reasoning = norte_core::ReasoningRequest::Effort(norte_core::ReasoningEffort::Low);
    let mut stream = model
        .stream(request)
        .await
        .map_err(|_| "SubQ Chat stream request failed")?;
    collect_stream(&mut stream, None).await
}

async fn responses_turn(
    model: &OpenAiResponses,
    messages: Vec<Message>,
    continuation: Option<ResponsesContinuation<'_>>,
    cleanup_ids: &mut Vec<String>,
) -> Result<Turn, Box<dyn Error>> {
    let options = ResponsesOptions {
        store: true,
        continuation,
        ..ResponsesOptions::default()
    };
    let mut request = ModelRequest::new(model.reference().clone(), messages);
    request.reasoning = norte_core::ReasoningRequest::Effort(norte_core::ReasoningEffort::Low);
    let mut stream = model
        .stream_with_options(request, options)
        .await
        .map_err(|_| "SubQ Responses stream request failed")?;
    collect_stream(&mut stream, Some(cleanup_ids)).await
}

async fn collect_stream(
    stream: &mut norte_core::ModelStream,
    mut cleanup_ids: Option<&mut Vec<String>>,
) -> Result<Turn, Box<dyn Error>> {
    let mut accumulator = StreamAccumulator::new(StreamLimits::default());
    let mut response_id = None;
    while let Some(event) = stream.next().await {
        let event = event.map_err(|_| "SubQ stream failed while reading response")?;
        if let StreamEvent::ResponseMetadata {
            provider_response_id,
            provider_conversation_id,
            ..
        } = &event
        {
            response_id.clone_from(provider_response_id);
            if let (Some(destination), Some(id)) =
                (cleanup_ids.as_deref_mut(), provider_conversation_id)
            {
                if safe_conversation_id(id) {
                    track_conversation(destination, id);
                }
            }
        }
        accumulator
            .apply(event)
            .map_err(|_| "Norte could not assemble the SubQ stream")?;
    }
    let result = accumulator
        .finish()
        .map_err(|_| "Norte could not finish the SubQ stream")?;
    Ok(Turn {
        text: Message::new(Role::Assistant, result.parts).text(),
        usage: result.usage,
        response_id,
    })
}
