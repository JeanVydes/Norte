//! Sequential `SubQ` prompt-cache observation using an identical synthetic prefix.

use std::{
    error::Error,
    time::{SystemTime, UNIX_EPOCH},
};

use futures_util::StreamExt;
use norte_core::{
    Message, Model, ModelRequest, StreamAccumulator, StreamEvent, StreamLimits, Usage,
};
use norte_http::{HttpClient, HttpMethod, HttpRequest};
use norte_openai::{OpenAiResponses, ResponsesOptions, WIRE_RESPONSES};

#[path = "support/subq_live.rs"]
mod subq_live_support;

use subq_live_support::{model_binding, reasoning_capabilities, subq_profile, subq_reference};

#[tokio::test]
#[ignore = "authorized paired SubQ cache observation; no concurrency"]
async fn subq_identical_responses_prefix_reports_cache_accounting() -> Result<(), Box<dyn Error>> {
    let profile = subq_profile(WIRE_RESPONSES)?;
    let model = OpenAiResponses::new(
        model_binding(subq_reference()?, profile.clone())?,
        reasoning_capabilities(),
    )?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let mut prompt = format!("Synthetic cache probe nonce {nonce}.\n");
    let filler = "Synthetic record C-17 has status stable, zone west, and batch 713.\n";
    while prompt.len() < 65_536 {
        prompt.push_str(filler);
    }
    prompt.push_str("The document marker is BLUE. Reply with exactly BLUE.");

    let first = one_response(&model, &profile, &prompt).await?;
    let second = one_response(&model, &profile, &prompt).await?;
    if !first.1.contains("BLUE") || !second.1.contains("BLUE") {
        return Err("SubQ cache observation did not return the synthetic marker".into());
    }
    println!(
        "SUBQ_EVIDENCE {{\"experiment\":\"identical_prefix_cache\",\"prompt_bytes\":{},\"first_input_tokens\":{},\"first_cache_read_tokens\":{},\"first_cache_write_tokens\":{},\"second_input_tokens\":{},\"second_cache_read_tokens\":{},\"second_cache_write_tokens\":{},\"first_output_tokens\":{},\"second_output_tokens\":{},\"both_answers_verified\":true,\"conversation_cleanup\":\"verified_per_turn\",\"classification\":\"observed\"}}",
        prompt.len(),
        first.0.input_tokens.unwrap_or_default(),
        first.0.cache_read_tokens.unwrap_or_default(),
        first.0.cache_write_tokens.unwrap_or_default(),
        second.0.input_tokens.unwrap_or_default(),
        second.0.cache_read_tokens.unwrap_or_default(),
        second.0.cache_write_tokens.unwrap_or_default(),
        first.0.output_tokens.unwrap_or_default(),
        second.0.output_tokens.unwrap_or_default(),
    );
    Ok(())
}

async fn one_response(
    model: &OpenAiResponses,
    profile: &norte_http::VendorProfile,
    prompt: &str,
) -> Result<(Usage, String), Box<dyn Error>> {
    let mut request = ModelRequest::new(model.reference().clone(), vec![Message::user(prompt)]);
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
    let work = async {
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
        Ok::<_, norte_core::Error>((
            result.usage,
            Message::new(norte_core::Role::Assistant, result.parts).text(),
        ))
    }
    .await;
    let cleanup = delete_conversation(profile, conversation.as_deref()).await;
    if cleanup.is_err() {
        return Err("failed to delete a SubQ cache-probe conversation".into());
    }
    Ok(work?)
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
