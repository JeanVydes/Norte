//! Quota-controlled large-context `SubQ` campaign through Norte's Responses adapter.
//!
//! Run with `cargo test -p norte-openai --test subq_live_context -- --ignored --nocapture`.

use std::error::Error;
use std::path::PathBuf;
use std::time::Instant;

use futures_util::StreamExt;
use norte_core::{Message, Model, ModelRequest, StreamAccumulator, StreamEvent, StreamLimits};
use norte_http::GenerationWire;
use norte_openai::{OpenAiResponses, ResponsesOptions, WIRE_RESPONSES};

#[path = "support/subq_context.rs"]
mod subq_context_support;
#[path = "support/subq_live.rs"]
mod subq_live_support;

use subq_context_support::{
    QuotaWindow, configured_stages, current_memory_snapshot, delete_conversation, error_class,
    error_code, error_kind, error_status, forget_cleanup_id, initial_bytes_per_token_milli,
    read_cleanup_id, remember_cleanup_id, synthetic_prompt, transport_retries,
};
use subq_live_support::{
    CONTEXT_LIMIT, SAVANT, model_binding, reasoning_capabilities, subq_profile, subq_reference,
};

const STAGES: &[u64] = &[128_000, 256_000, 512_000, 1_000_000, 2_000_000, 3_500_000];
const OUTPUT_LIMIT: u64 = 512;

#[tokio::test]
#[ignore = "authorized large-context SubQ campaign; consumes provider quota"]
#[allow(
    clippy::too_many_lines,
    reason = "one sequential campaign keeps quota accounting and resource cleanup auditable"
)]
async fn subq_savant_large_context_stages_are_measured_and_cleaned() -> Result<(), Box<dyn Error>> {
    let profile = subq_profile(WIRE_RESPONSES)?;
    if std::env::var("NORTE_SUBQ_CONTEXT_CLEANUP_ONLY").as_deref() == Ok("1") {
        let path = PathBuf::from(
            std::env::var_os("NORTE_SUBQ_CONTEXT_CLEANUP_ID_FILE")
                .ok_or("NORTE_SUBQ_CONTEXT_CLEANUP_ID_FILE is required")?,
        );
        let id = read_cleanup_id(&path)?;
        return match delete_conversation(&profile, Some(&id)).await {
            Ok(attempts) => {
                forget_cleanup_id(Some(path))?;
                println!(
                    "SUBQ_CLEANUP_EVIDENCE {{\"status\":\"verified\",\"attempts\":{attempts}}}"
                );
                Ok(())
            }
            Err(error) => {
                println!(
                    "SUBQ_CLEANUP_EVIDENCE {{\"status\":\"failed\",\"error_class\":\"{}\",\"error_kind\":\"{}\",\"error_code\":\"{}\",\"error_status\":{},\"cleanup_id_retained\":true}}",
                    error_class(&error),
                    error_kind(&error),
                    error_code(&error),
                    error_status(&error),
                );
                Err("SubQ conversation cleanup failed".into())
            }
        };
    }
    let model = OpenAiResponses::new(
        model_binding(subq_reference()?, profile.clone())?,
        reasoning_capabilities(),
    )?;
    let mut quota = QuotaWindow::default();
    let stages = configured_stages(STAGES, CONTEXT_LIMIT)?;
    let mut bytes_per_token_milli = initial_bytes_per_token_milli()?;
    for target_tokens in &stages {
        quota.admit(*target_tokens).await;
        let memory_before = current_memory_snapshot();
        let prep_started = Instant::now();
        let prompt = synthetic_prompt(*target_tokens, bytes_per_token_milli);
        let prompt_bytes = prompt.len();
        let mut request = ModelRequest::new(model.reference().clone(), vec![Message::user(prompt)]);
        request.params.max_output_tokens = Some(OUTPUT_LIMIT);
        request.reasoning = norte_core::ReasoningRequest::Effort(norte_core::ReasoningEffort::Low);
        let encode_started = Instant::now();
        let body_bytes = serde_json::to_vec(&model.request_body(&request)?)?.len();
        let encode_ms = encode_started.elapsed().as_millis();
        let memory_after_encode = current_memory_snapshot();
        let prep_ms = prep_started.elapsed().as_millis();
        println!("SUBQ_STAGE_START target_tokens={target_tokens} prompt_bytes={prompt_bytes}");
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
            Err(error) => {
                println!(
                    "SUBQ_EVIDENCE {{\"stage_target_tokens\":{target_tokens},\"prompt_bytes\":{prompt_bytes},\"request_body_bytes\":{body_bytes},\"classification\":\"request_error\",\"error_class\":\"{}\",\"error_kind\":\"{}\",\"error_code\":\"{}\",\"error_status\":{},\"transport_retries\":{}}}",
                    error_class(&error),
                    error_kind(&error),
                    error_code(&error),
                    error_status(&error),
                    transport_retries(&error),
                );
                return Err("SubQ rejected a large-context stage".into());
            }
        };
        let response_opened = Instant::now();
        let mut first_event_ms = None;
        let mut first_text_ms = None;
        let mut conversation_id = None;
        let mut response_id = None;
        let mut accumulator = StreamAccumulator::new(StreamLimits::default());
        while let Some(event) = stream.next().await {
            let event = match event {
                Ok(event) => event,
                Err(error) => {
                    let cleanup_marker = conversation_id
                        .as_deref()
                        .and_then(|id| remember_cleanup_id(id).ok().flatten());
                    let cleanup_marker_persisted = cleanup_marker.is_some();
                    let cleanup = delete_conversation(&profile, conversation_id.as_deref()).await;
                    let cleanup_attempts = cleanup.as_ref().copied().unwrap_or_default();
                    let cleanup_marker_removed =
                        cleanup.is_ok() && forget_cleanup_id(cleanup_marker).is_ok();
                    let cleanup_error = cleanup.as_ref().err();
                    println!(
                        "SUBQ_EVIDENCE {{\"stage_target_tokens\":{target_tokens},\"prompt_bytes\":{prompt_bytes},\"classification\":\"stream_error\",\"error_class\":\"{}\",\"error_kind\":\"{}\",\"error_code\":\"{}\",\"error_status\":{},\"transport_retries\":{},\"conversation_cleanup\":\"{}\",\"cleanup_attempts\":{cleanup_attempts},\"cleanup_error_class\":\"{}\",\"cleanup_error_kind\":\"{}\",\"cleanup_error_code\":\"{}\",\"cleanup_error_status\":{},\"cleanup_id_persisted\":{cleanup_marker_persisted},\"cleanup_id_marker_removed\":{cleanup_marker_removed}}}",
                        error_class(&error),
                        error_kind(&error),
                        error_code(&error),
                        error_status(&error),
                        transport_retries(&error),
                        if cleanup.is_ok() {
                            "verified"
                        } else {
                            "failed"
                        },
                        cleanup_error.map_or("none", error_class),
                        cleanup_error.map_or("none", error_kind),
                        cleanup_error.map_or("none", error_code),
                        cleanup_error.map(error_status).unwrap_or_default(),
                    );
                    return Err("SubQ large-context stream failed".into());
                }
            };
            let elapsed = response_opened.elapsed().as_millis();
            if first_event_ms.is_none() {
                first_event_ms = Some(elapsed);
            }
            match &event {
                StreamEvent::ResponseMetadata {
                    provider_conversation_id: Some(id),
                    provider_response_id: response,
                    ..
                } => {
                    conversation_id = Some(id.clone());
                    response_id = response.clone();
                }
                StreamEvent::TextDelta { text, .. } if !text.is_empty() => {
                    first_text_ms.get_or_insert(elapsed);
                }
                _ => {}
            }
            accumulator.apply(event)?;
        }
        let result = accumulator.finish()?;
        let cleanup_started = Instant::now();
        let cleanup_marker = conversation_id
            .as_deref()
            .and_then(|id| remember_cleanup_id(id).ok().flatten());
        let cleanup_marker_persisted = cleanup_marker.is_some();
        let cleanup = delete_conversation(&profile, conversation_id.as_deref()).await;
        let cleanup_attempts = cleanup.as_ref().copied().unwrap_or_default();
        let cleanup_marker_removed = cleanup.is_ok() && forget_cleanup_id(cleanup_marker).is_ok();
        let cleanup_error = cleanup.as_ref().err();
        let cleanup_ms = cleanup_started.elapsed().as_millis();
        let memory_after_cleanup = current_memory_snapshot();
        let text = norte_core::Message::new(norte_core::Role::Assistant, result.parts).text();
        let expected = ["amber-17", "violet-42", "cedar-93"];
        let facts_found = expected.iter().filter(|fact| text.contains(**fact)).count();
        let actual_tokens = result.usage.input_tokens.unwrap_or_default();
        if actual_tokens > 0 {
            bytes_per_token_milli = u64::try_from(prompt_bytes)?
                .saturating_mul(1_000)
                .checked_div(actual_tokens)
                .unwrap_or_default();
        }
        let inference_classification = if actual_tokens <= CONTEXT_LIMIT && facts_found == 3 {
            "verified"
        } else if actual_tokens > CONTEXT_LIMIT {
            "provider_reported_context_over_limit"
        } else {
            "incomplete_retrieval"
        };
        let classification = if cleanup.is_ok() {
            inference_classification
        } else {
            "inference_verified_cleanup_failed"
        };
        let memory_supported = memory_before.is_some()
            && memory_after_encode.is_some()
            && memory_after_cleanup.is_some();
        let process_hwm_delta_kib = memory_before
            .zip(memory_after_cleanup)
            .map(|(before, after)| after.hwm_kib.saturating_sub(before.hwm_kib))
            .unwrap_or_default();
        println!(
            "SUBQ_EVIDENCE {{\"stage_target_tokens\":{target_tokens},\"model\":\"{SAVANT}\",\"provider_context_limit\":{CONTEXT_LIMIT},\"prompt_bytes\":{prompt_bytes},\"request_body_bytes\":{body_bytes},\"encode_ms\":{encode_ms},\"process_memory_supported\":{memory_supported},\"rss_before_kib\":{},\"rss_after_encode_kib\":{},\"rss_after_cleanup_attempt_kib\":{},\"process_hwm_before_kib\":{},\"process_hwm_after_cleanup_attempt_kib\":{},\"process_hwm_delta_kib\":{process_hwm_delta_kib},\"actual_input_tokens\":{actual_tokens},\"output_tokens\":{},\"cached_input_tokens\":{},\"reasoning_tokens\":{},\"prep_ms\":{},\"open_to_first_event_ms\":{},\"open_to_first_text_ms\":{},\"complete_ms\":{},\"cleanup_ms\":{cleanup_ms},\"cleanup_attempts\":{cleanup_attempts},\"cleanup_status\":\"{}\",\"cleanup_error_class\":\"{}\",\"cleanup_error_kind\":\"{}\",\"cleanup_error_code\":\"{}\",\"cleanup_error_status\":{},\"cleanup_id_persisted\":{cleanup_marker_persisted},\"cleanup_id_marker_removed\":{cleanup_marker_removed},\"facts_found\":{facts_found},\"response_id_observed\":{},\"classification\":\"{classification}\"}}",
            memory_before
                .map(|snapshot| snapshot.rss_kib)
                .unwrap_or_default(),
            memory_after_encode
                .map(|snapshot| snapshot.rss_kib)
                .unwrap_or_default(),
            memory_after_cleanup
                .map(|snapshot| snapshot.rss_kib)
                .unwrap_or_default(),
            memory_before
                .map(|snapshot| snapshot.hwm_kib)
                .unwrap_or_default(),
            memory_after_cleanup
                .map(|snapshot| snapshot.hwm_kib)
                .unwrap_or_default(),
            result.usage.output_tokens.unwrap_or_default(),
            result.usage.cache_read_tokens.unwrap_or_default(),
            result.usage.reasoning_tokens.unwrap_or_default(),
            prep_ms,
            first_event_ms.unwrap_or_default(),
            first_text_ms.unwrap_or_default(),
            response_opened.elapsed().as_millis(),
            if cleanup.is_ok() {
                "verified"
            } else {
                "failed"
            },
            cleanup_error.map_or("none", error_class),
            cleanup_error.map_or("none", error_kind),
            cleanup_error.map_or("none", error_code),
            cleanup_error.map(error_status).unwrap_or_default(),
            response_id.is_some(),
        );
        if cleanup.is_err() {
            return Err("SubQ inference completed but conversation cleanup failed".into());
        }
        if classification != "verified" {
            return Err(
                "large-context stage did not verify all distributed synthetic facts".into(),
            );
        }
        quota.record(actual_tokens);
    }
    Ok(())
}
