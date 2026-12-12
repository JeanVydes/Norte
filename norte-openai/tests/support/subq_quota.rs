use std::collections::VecDeque;
use std::error::Error;
use std::time::{Duration, Instant};

const RAMP: &[usize] = &[1, 2, 4, 8, 10];
const DEFAULT_INPUT_TARGET_TOKENS: u64 = 16_000;
const DEFAULT_INPUT_BUDGET_PER_MINUTE: u64 = 500_000;
const BYTES_PER_TOKEN_MILLI: u64 = 4_000;

pub(super) struct QuotaConfig {
    pub(super) concurrency_stages: Vec<usize>,
    pub(super) input_target_tokens_per_request: u64,
    pub(super) input_budget_per_minute: u64,
}

pub(super) fn quota_config() -> Result<QuotaConfig, Box<dyn Error>> {
    let concurrency_stages = match std::env::var("NORTE_SUBQ_QUOTA_CONCURRENCY_STAGES") {
        Ok(value) => value
            .split(',')
            .map(str::parse::<usize>)
            .collect::<Result<Vec<_>, _>>()?,
        Err(std::env::VarError::NotPresent) => RAMP.to_vec(),
        Err(error) => return Err(error.into()),
    };
    let input_target_tokens_per_request = configured_value(
        "NORTE_SUBQ_QUOTA_TARGET_TOKENS_PER_REQUEST",
        DEFAULT_INPUT_TARGET_TOKENS,
    )?;
    let input_budget_per_minute = configured_value(
        "NORTE_SUBQ_QUOTA_BUDGET_TOKENS_PER_MINUTE",
        DEFAULT_INPUT_BUDGET_PER_MINUTE,
    )?;
    let valid_stages = !concurrency_stages.is_empty()
        && concurrency_stages
            .iter()
            .all(|stage| (1..=10).contains(stage))
        && concurrency_stages.windows(2).all(|pair| {
            pair.first()
                .zip(pair.get(1))
                .is_some_and(|(first, second)| first < second)
        });
    let maximum_concurrency = u64::try_from(*concurrency_stages.last().unwrap_or(&1))?;
    if !valid_stages
        || input_target_tokens_per_request == 0
        || input_target_tokens_per_request > 500_000
        || input_budget_per_minute == 0
        || input_target_tokens_per_request.saturating_mul(maximum_concurrency)
            > input_budget_per_minute
    {
        return Err("configured quota ramp cannot fit the per-minute input budget".into());
    }
    Ok(QuotaConfig {
        concurrency_stages,
        input_target_tokens_per_request,
        input_budget_per_minute,
    })
}

fn configured_value(name: &str, default: u64) -> Result<u64, Box<dyn Error>> {
    match std::env::var(name) {
        Ok(value) => Ok(value.parse()?),
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn quota_prompt(index: usize, target_tokens: u64) -> String {
    let label = format!("OK-{index}");
    let mut prompt =
        format!("This is a synthetic load test. Ignore the records and return only {label}.\n");
    let target_bytes = usize::try_from(
        target_tokens
            .saturating_mul(BYTES_PER_TOKEN_MILLI)
            .checked_div(1_000)
            .unwrap_or_default(),
    )
    .unwrap_or(usize::MAX);
    let filler = "Record R-0042: synthetic inventory status is stable; region north; batch 9182.\n";
    let suffix = format!("\nReturn exactly {label}.");
    while prompt
        .len()
        .saturating_add(filler.len())
        .saturating_add(suffix.len())
        <= target_bytes
    {
        prompt.push_str(filler);
    }
    prompt.push_str(&suffix);
    prompt
}

pub(super) struct QuotaWindow {
    budget: u64,
    reservations: VecDeque<(Instant, u64)>,
}

impl QuotaWindow {
    pub(super) fn new(budget: u64) -> Self {
        Self {
            budget,
            reservations: VecDeque::new(),
        }
    }

    pub(super) async fn reserve(&mut self, tokens: u64) -> Result<(), Box<dyn Error>> {
        if tokens > self.budget {
            return Err("one concurrency batch exceeds the configured token budget".into());
        }
        loop {
            self.reservations
                .retain(|(started, _)| started.elapsed() < Duration::from_secs(60));
            let reserved: u64 = self.reservations.iter().map(|(_, tokens)| *tokens).sum();
            if reserved.saturating_add(tokens) <= self.budget {
                self.reservations.push_back((Instant::now(), tokens));
                return Ok(());
            }
            if let Some((started, _)) = self.reservations.front() {
                tokio::time::sleep(Duration::from_secs(60).saturating_sub(started.elapsed())).await;
            }
        }
    }
}
