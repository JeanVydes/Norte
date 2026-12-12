use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use futures_util::future::join_all;
use norte_openai::OpenAiChat;

use super::subq_quota_request::Outcome;
use super::subq_quota_support::{QuotaWindow, quota_prompt};

pub(super) const OUTPUT_LIMIT: u64 = 256;

pub(super) async fn run_batch(
    model: Arc<OpenAiChat>,
    concurrency: usize,
    config: &super::subq_quota_support::QuotaConfig,
    quota: &mut QuotaWindow,
) -> Result<BatchEvidence, Box<dyn Error>> {
    let estimated_input_tokens = config
        .input_target_tokens_per_request
        .saturating_mul(u64::try_from(concurrency)?);
    let quota_wait_started = Instant::now();
    quota.reserve(estimated_input_tokens).await?;
    let quota_wait_ms = quota_wait_started.elapsed().as_millis();
    let current = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let started = Instant::now();
    let mut outcomes = join_all((0..concurrency).map(|index| {
        super::subq_quota_request::run_one(
            Arc::clone(&model),
            index,
            config.input_target_tokens_per_request,
            Arc::clone(&current),
            Arc::clone(&peak),
        )
    }))
    .await;
    outcomes.sort_by_key(|result| result.elapsed_ms);
    Ok(BatchEvidence {
        concurrency,
        peak: peak.load(Ordering::SeqCst),
        quota_wait_ms,
        elapsed_ms: started.elapsed().as_millis(),
        outcomes,
    })
}

pub(super) struct BatchEvidence {
    concurrency: usize,
    peak: usize,
    quota_wait_ms: u128,
    elapsed_ms: u128,
    outcomes: Vec<Outcome>,
}

impl BatchEvidence {
    pub(super) fn classification(&self) -> &'static str {
        if self.successes() == self.concurrency {
            "verified"
        } else if self.stops_on_provider_error() {
            "provider_error_stop"
        } else {
            "semantic_mismatch_continue"
        }
    }

    fn successes(&self) -> usize {
        self.outcomes
            .iter()
            .filter(|result| result.classification == "verified")
            .count()
    }

    fn stops_on_provider_error(&self) -> bool {
        self.outcomes.iter().any(|result| {
            matches!(
                result.classification,
                "rate_limited"
                    | "auth_rejected"
                    | "permission_or_quota_rejected"
                    | "provider_error"
                    | "cancelled"
                    | "transport_or_sdk_error"
            )
        })
    }

    pub(super) fn emit(&self, config: &super::subq_quota_support::QuotaConfig) {
        let input_tokens: u64 = self.outcomes.iter().map(|result| result.input_tokens).sum();
        let output_tokens: u64 = self
            .outcomes
            .iter()
            .map(|result| result.output_tokens)
            .sum();
        let reasoning_tokens: u64 = self
            .outcomes
            .iter()
            .map(|result| result.reasoning_tokens)
            .sum();
        let p50_ms = percentile(&self.outcomes, 50, |result| result.elapsed_ms);
        let p95_ms = percentile(&self.outcomes, 95, |result| result.elapsed_ms);
        let mut first_texts: Vec<u128> = self
            .outcomes
            .iter()
            .filter_map(|result| (result.first_text_ms > 0).then_some(result.first_text_ms))
            .collect();
        first_texts.sort_unstable();
        let first_visible_text_p50_ms = percentile(&first_texts, 50, |millis| *millis);
        let failure = self
            .outcomes
            .iter()
            .find(|result| result.classification != "verified")
            .map_or("none", |result| result.classification);
        let failure_detail = self
            .outcomes
            .iter()
            .find(|result| result.classification != "verified")
            .map_or("none", |result| result.provider_error_class);
        println!(
            "SUBQ_EVIDENCE {{\"model\":\"subq-savant-1.4\",\"requested_concurrency\":{},\"client_active_peak\":{},\"requests\":{},\"target_input_tokens_per_request\":{},\"estimated_batch_input_tokens\":{},\"input_budget_tokens_per_minute\":{},\"max_output_tokens_per_request\":{OUTPUT_LIMIT},\"quota_wait_ms\":{},\"prompt_bytes_per_request\":{},\"successes\":{},\"input_tokens\":{input_tokens},\"output_tokens\":{output_tokens},\"reasoning_tokens\":{reasoning_tokens},\"batch_elapsed_ms\":{},\"p50_ms\":{p50_ms},\"p95_ms\":{p95_ms},\"first_visible_text_p50_ms\":{first_visible_text_p50_ms},\"first_failure_class\":\"{failure}\",\"mismatch_labels\":\"{}\",\"first_failure_detail\":\"{failure_detail}\",\"request_outcomes\":[{}],\"classification\":\"{}\"}}",
            self.concurrency,
            self.peak,
            self.outcomes.len(),
            config.input_target_tokens_per_request,
            config
                .input_target_tokens_per_request
                .saturating_mul(self.concurrency as u64),
            config.input_budget_per_minute,
            self.quota_wait_ms,
            quota_prompt(0, config.input_target_tokens_per_request).len(),
            self.successes(),
            self.elapsed_ms,
            mismatch_labels(&self.outcomes),
            request_outcomes(&self.outcomes),
            self.classification(),
        );
    }
}

fn mismatch_labels(outcomes: &[Outcome]) -> String {
    outcomes
        .iter()
        .filter(|result| result.classification != "verified")
        .map(|result| {
            result
                .observed_label
                .map_or_else(|| "none".to_owned(), |index| format!("OK-{index}"))
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn request_outcomes(outcomes: &[Outcome]) -> String {
    outcomes
        .iter()
        .map(|result| {
            let observed_label = result
                .observed_label
                .map_or_else(|| "null".to_owned(), |index| format!("\"OK-{index}\""));
            format!(
                "{{\"index\":{},\"classification\":\"{}\",\"input_tokens\":{},\"output_tokens\":{},\"reasoning_tokens\":{},\"answer_chars\":{},\"answer_class\":\"{}\",\"observed_label\":{observed_label}}}",
                result.index,
                result.classification,
                result.input_tokens,
                result.output_tokens,
                result.reasoning_tokens,
                result.answer_chars,
                result.answer_class,
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn percentile<T>(values: &[T], percentile: usize, measure: impl Fn(&T) -> u128) -> u128 {
    let index = values
        .len()
        .saturating_mul(percentile)
        .div_ceil(100)
        .saturating_sub(1);
    values.get(index).map_or(0, measure)
}
