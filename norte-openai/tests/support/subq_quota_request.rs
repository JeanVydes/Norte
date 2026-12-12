use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use futures_util::StreamExt;
use norte_core::{Message, Model, ModelRequest, StreamAccumulator, StreamEvent, StreamLimits};
use norte_openai::OpenAiChat;

use super::subq_quota_ramp::OUTPUT_LIMIT;
use super::subq_quota_support::quota_prompt;

pub(super) async fn run_one(
    model: Arc<OpenAiChat>,
    index: usize,
    target_tokens: u64,
    current: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
) -> Outcome {
    let active = current.fetch_add(1, Ordering::SeqCst).saturating_add(1);
    peak.fetch_max(active, Ordering::SeqCst);
    let started = Instant::now();
    let result = async {
        let label = format!("OK-{index}");
        let mut request = ModelRequest::new(
            model.reference().clone(),
            vec![Message::user(quota_prompt(index, target_tokens))],
        );
        request.params.max_output_tokens = Some(OUTPUT_LIMIT);
        request.reasoning = norte_core::ReasoningRequest::Effort(norte_core::ReasoningEffort::Low);
        let mut stream = model.stream(request).await.map_err(classify_error)?;
        let mut first_text_ms = None;
        let mut accumulator = StreamAccumulator::new(StreamLimits::default());
        while let Some(event) = stream.next().await {
            let event = event.map_err(classify_error)?;
            if let StreamEvent::TextDelta { text, .. } = &event {
                if !text.is_empty() {
                    first_text_ms.get_or_insert(started.elapsed().as_millis());
                }
            }
            accumulator
                .apply(event)
                .map_err(|_| ("stream_assembly_error", "none"))?;
        }
        let response = accumulator
            .finish()
            .map_err(|_| ("stream_finish_error", "none"))?;
        let answer = Message::new(norte_core::Role::Assistant, response.parts).text();
        let observed_label = (0..10).find(|candidate| answer.contains(&format!("OK-{candidate}")));
        let normalized = answer
            .trim()
            .trim_matches(|character: char| !character.is_ascii_alphanumeric() && character != '-');
        let answer_class = if normalized == label {
            "exact_label"
        } else if answer.trim().is_empty() {
            "empty"
        } else if answer.contains(&label) {
            "expected_label_with_extra_text"
        } else if observed_label.is_some() {
            "different_load_label"
        } else if normalized.eq_ignore_ascii_case("OK") {
            "generic_ok"
        } else {
            "nonmatching_text"
        };
        let classification = if normalized == label {
            "verified"
        } else if answer.contains(&label) {
            "answer_format_variance"
        } else if observed_label.is_some() {
            "cross_request_label_mismatch"
        } else {
            "mismatched_synthetic_label"
        };
        Ok::<Outcome, (&'static str, &'static str)>(Outcome {
            elapsed_ms: started.elapsed().as_millis(),
            first_text_ms: first_text_ms.unwrap_or_default(),
            input_tokens: response.usage.input_tokens.unwrap_or_default(),
            output_tokens: response.usage.output_tokens.unwrap_or_default(),
            reasoning_tokens: response.usage.reasoning_tokens.unwrap_or_default(),
            classification,
            observed_label,
            provider_error_class: "none",
            index,
            answer_chars: answer.chars().count(),
            answer_class,
        })
    }
    .await;
    current.fetch_sub(1, Ordering::SeqCst);
    match result {
        Ok(outcome) => outcome,
        Err((classification, provider_error_class)) => Outcome {
            elapsed_ms: started.elapsed().as_millis(),
            first_text_ms: 0,
            input_tokens: 0,
            output_tokens: 0,
            reasoning_tokens: 0,
            classification,
            observed_label: None,
            provider_error_class,
            index,
            answer_chars: 0,
            answer_class: "not_received",
        },
    }
}

fn classify_error(error: norte_core::Error) -> (&'static str, &'static str) {
    match error {
        norte_core::Error::Provider(provider) if provider.status == Some(429) => {
            ("rate_limited", "rate_limited")
        }
        norte_core::Error::Provider(provider) if provider.status == Some(401) => {
            ("auth_rejected", "authentication")
        }
        norte_core::Error::Provider(provider) if provider.status == Some(403) => (
            "permission_or_quota_rejected",
            provider_error_class(provider.code.as_deref()),
        ),
        norte_core::Error::Provider(_) => ("provider_error", "other_provider_error"),
        norte_core::Error::Cancelled => ("cancelled", "none"),
        _ => ("transport_or_sdk_error", "none"),
    }
}

fn provider_error_class(code: Option<&str>) -> &'static str {
    match code {
        Some("insufficient_quota" | "quota_exceeded" | "rate_limit_exceeded") => "quota",
        Some("model_not_found" | "model_not_allowed" | "model_access_denied") => "model_access",
        Some(_) => "other_provider_code",
        None => "none",
    }
}

pub(super) struct Outcome {
    pub(super) elapsed_ms: u128,
    #[allow(
        dead_code,
        reason = "first-visible-text timing is emitted in each ramp record"
    )]
    pub(super) first_text_ms: u128,
    pub(super) input_tokens: u64,
    pub(super) output_tokens: u64,
    pub(super) reasoning_tokens: u64,
    pub(super) classification: &'static str,
    pub(super) observed_label: Option<usize>,
    pub(super) provider_error_class: &'static str,
    pub(super) index: usize,
    pub(super) answer_chars: usize,
    pub(super) answer_class: &'static str,
}
