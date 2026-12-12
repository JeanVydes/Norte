//! Sequential quota-controlled concurrency ramp for `SubQ` Chat.
//!
//! Run with `cargo test -p norte-openai --test subq_live_quota -- --ignored --nocapture`.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use futures_util::{StreamExt, future::join_all};
use norte_core::{Message, Model, ModelRequest, StreamAccumulator, StreamEvent, StreamLimits};
use norte_http::WireAdapter;
use norte_openai::{OpenAiChat, WIRE_CHAT};

#[path = "support/subq_live.rs"]
mod subq_live_support;

use subq_live_support::{reasoning_capabilities, subq_profile, subq_reference};

const RAMP: &[usize] = &[1, 2, 4, 8, 10];

#[tokio::test]
#[ignore = "authorized sequential SubQ concurrency ramp; respects documented 10-request ceiling"]
async fn subq_chat_quota_controlled_concurrency_ramp() -> Result<(), Box<dyn Error>> {
    let model = Arc::new(OpenAiChat::new(
        subq_reference()?,
        subq_profile(WIRE_CHAT)?,
        reasoning_capabilities(),
    )?);

    for concurrency in RAMP {
        let current = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let started = Instant::now();
        let outcomes = join_all((0..*concurrency).map(|index| {
            run_one(
                Arc::clone(&model),
                index,
                Arc::clone(&current),
                Arc::clone(&peak),
            )
        }))
        .await;
        let elapsed_ms = started.elapsed().as_millis();
        let mut outcomes = outcomes;
        outcomes.sort_by_key(|result| result.elapsed_ms);
        let successes = outcomes
            .iter()
            .filter(|result| result.classification == "verified")
            .count();
        let input_tokens: u64 = outcomes.iter().map(|result| result.input_tokens).sum();
        let output_tokens: u64 = outcomes.iter().map(|result| result.output_tokens).sum();
        let p50_ms = percentile(&outcomes, 50);
        let p95_ms = percentile(&outcomes, 95);
        let mut first_texts: Vec<u128> = outcomes
            .iter()
            .filter_map(|result| (result.first_text_ms > 0).then_some(result.first_text_ms))
            .collect();
        first_texts.sort_unstable();
        let first_visible_text_p50_ms = percentile_values(&first_texts, 50);
        let failure = outcomes
            .iter()
            .find(|result| result.classification != "verified")
            .map_or("none", |result| result.classification);
        let classification = if successes == *concurrency {
            "verified"
        } else if outcomes
            .iter()
            .any(|result| result.classification == "rate_limited")
        {
            "rate_limited_stop"
        } else {
            "failed_stop"
        };
        println!(
            "SUBQ_EVIDENCE {{\"model\":\"subq-savant-1.4\",\"requested_concurrency\":{concurrency},\"client_active_peak\":{},\"requests\":{},\"successes\":{successes},\"input_tokens\":{input_tokens},\"output_tokens\":{output_tokens},\"batch_elapsed_ms\":{elapsed_ms},\"p50_ms\":{p50_ms},\"p95_ms\":{p95_ms},\"first_visible_text_p50_ms\":{first_visible_text_p50_ms},\"first_failure_class\":\"{failure}\",\"classification\":\"{classification}\"}}",
            peak.load(Ordering::SeqCst),
            outcomes.len(),
        );
        if classification != "verified" {
            break;
        }
    }
    Ok(())
}

async fn run_one(
    model: Arc<OpenAiChat>,
    index: usize,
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
            vec![Message::user(format!("Return exactly {label}."))],
        );
        request.params.max_output_tokens = Some(256);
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
                .map_err(|_| "stream_assembly_error")?;
        }
        let response = accumulator.finish().map_err(|_| "stream_finish_error")?;
        let answer = Message::new(norte_core::Role::Assistant, response.parts).text();
        let normalized = answer
            .trim()
            .trim_matches(|character: char| !character.is_ascii_alphanumeric() && character != '-');
        let classification = if normalized == label {
            "verified"
        } else if answer.contains(&label) {
            "answer_format_variance"
        } else {
            "mismatched_synthetic_label"
        };
        Ok::<Outcome, &'static str>(Outcome {
            elapsed_ms: started.elapsed().as_millis(),
            first_text_ms: first_text_ms.unwrap_or_default(),
            input_tokens: response.usage.input_tokens.unwrap_or_default(),
            output_tokens: response.usage.output_tokens.unwrap_or_default(),
            classification,
        })
    }
    .await;
    current.fetch_sub(1, Ordering::SeqCst);
    match result {
        Ok(outcome) => outcome,
        Err(classification) => Outcome {
            elapsed_ms: started.elapsed().as_millis(),
            first_text_ms: 0,
            input_tokens: 0,
            output_tokens: 0,
            classification,
        },
    }
}

fn classify_error(error: norte_core::Error) -> &'static str {
    match error {
        norte_core::Error::Provider(provider) if provider.status == Some(429) => "rate_limited",
        norte_core::Error::Provider(provider) if provider.status == Some(401) => "auth_rejected",
        norte_core::Error::Provider(provider) if provider.status == Some(403) => {
            "permission_or_quota_rejected"
        }
        norte_core::Error::Provider(_) => "provider_error",
        norte_core::Error::Cancelled => "cancelled",
        _ => "transport_or_sdk_error",
    }
}

fn percentile(outcomes: &[Outcome], percentile: usize) -> u128 {
    let index = outcomes
        .len()
        .saturating_mul(percentile)
        .div_ceil(100)
        .saturating_sub(1);
    outcomes.get(index).map_or(0, |outcome| outcome.elapsed_ms)
}

fn percentile_values(values: &[u128], percentile: usize) -> u128 {
    let index = values
        .len()
        .saturating_mul(percentile)
        .div_ceil(100)
        .saturating_sub(1);
    values.get(index).copied().unwrap_or_default()
}

struct Outcome {
    elapsed_ms: u128,
    #[allow(
        dead_code,
        reason = "first-visible-text timing is emitted in each ramp record"
    )]
    first_text_ms: u128,
    input_tokens: u64,
    output_tokens: u64,
    classification: &'static str,
}
