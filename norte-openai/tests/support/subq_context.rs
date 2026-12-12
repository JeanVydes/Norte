use std::collections::VecDeque;
use std::error::Error;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use norte_core::ProviderErrorKind;

const INPUT_BUDGET_PER_MINUTE: u64 = 4_500_000;

#[derive(Clone, Copy)]
pub(super) struct MemorySnapshot {
    pub(super) rss_kib: u64,
    pub(super) hwm_kib: u64,
}

pub(super) fn configured_stages(
    defaults: &[u64],
    context_limit: u64,
) -> Result<Vec<u64>, Box<dyn Error>> {
    let stages: Vec<u64> = match std::env::var("NORTE_SUBQ_CONTEXT_STAGES") {
        Ok(value) => value
            .split(',')
            .map(str::parse::<u64>)
            .collect::<Result<Vec<_>, _>>()?,
        Err(std::env::VarError::NotPresent) => defaults.to_vec(),
        Err(error) => return Err(error.into()),
    };
    if stages.is_empty()
        || stages
            .iter()
            .any(|stage| *stage == 0 || *stage > context_limit)
    {
        return Err("context stages must be between 1 and the documented context limit".into());
    }
    Ok(stages)
}

pub(super) fn initial_bytes_per_token_milli() -> Result<u64, Box<dyn Error>> {
    let value = match std::env::var("NORTE_SUBQ_CONTEXT_BYTES_PER_TOKEN_MILLI") {
        Ok(value) => value.parse::<u64>()?,
        // This ratio was calibrated against verified 3.5M and 3.7M runs.
        Err(std::env::VarError::NotPresent) => 4_000,
        Err(error) => return Err(error.into()),
    };
    if value == 0 {
        return Err("NORTE_SUBQ_CONTEXT_BYTES_PER_TOKEN_MILLI must be positive".into());
    }
    Ok(value)
}

pub(super) fn current_memory_snapshot() -> Option<MemorySnapshot> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let mut rss_kib = None;
    let mut hwm_kib = None;
    for line in status.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if !matches!(name, "VmRSS" | "VmHWM") {
            continue;
        }
        let parsed = value.split_whitespace().next()?.parse().ok()?;
        match name {
            "VmRSS" => rss_kib = Some(parsed),
            "VmHWM" => hwm_kib = Some(parsed),
            _ => {}
        }
    }
    Some(MemorySnapshot {
        rss_kib: rss_kib?,
        hwm_kib: hwm_kib?,
    })
}

#[derive(Default)]
pub(super) struct QuotaWindow {
    starts: VecDeque<(Instant, u64)>,
}

impl QuotaWindow {
    pub(super) async fn admit(&mut self, estimate: u64) {
        loop {
            self.starts
                .retain(|(started, _)| started.elapsed() < Duration::from_secs(60));
            let used: u64 = self.starts.iter().map(|(_, tokens)| *tokens).sum();
            if used.saturating_add(estimate) <= INPUT_BUDGET_PER_MINUTE {
                return;
            }
            if let Some((started, _)) = self.starts.front() {
                tokio::time::sleep(Duration::from_secs(60).saturating_sub(started.elapsed())).await;
            }
        }
    }

    pub(super) fn record(&mut self, actual: u64) {
        self.starts.push_back((Instant::now(), actual));
    }
}

pub(super) fn synthetic_prompt(target_tokens: u64, bytes_per_token_milli: u64) -> String {
    let target_bytes = usize::try_from(
        target_tokens
            .saturating_mul(bytes_per_token_milli)
            .checked_div(1_000)
            .unwrap_or_default(),
    )
    .unwrap_or(usize::MAX);
    let facts = "START_FACT=amber-17\n";
    let tail = "\nEND_FACT=cedar-93\nAnswer with the exact START_FACT, MIDDLE_FACT and END_FACT values only.";
    let filler = "Record R-0042: synthetic inventory status is stable; region north; batch 9182.\n";
    let middle = "MIDDLE_FACT=violet-42\n";
    let fixed_capacity = facts
        .len()
        .saturating_add(tail.len())
        .saturating_add(middle.len());
    let content_capacity = target_bytes.saturating_sub(fixed_capacity);
    let mut body = String::with_capacity(target_bytes);
    body.push_str(facts);
    while body.len() < facts.len().saturating_add(content_capacity / 2) {
        body.push_str(filler);
    }
    body.push_str(middle);
    while body.len() < facts.len().saturating_add(content_capacity) {
        body.push_str(filler);
    }
    body.push_str(tail);
    body
}

pub(super) async fn delete_conversation(
    profile: &norte_http::VendorProfile,
    id: Option<&str>,
) -> Result<u8, norte_core::Error> {
    let Some(id) = id else { return Ok(0) };
    let client = norte_http::HttpClient::new()?;
    for attempt in 0..5_u8 {
        let request = norte_http::HttpRequest::on(
            profile,
            norte_http::HttpMethod::Delete,
            &format!("conversations/{id}"),
        )?;
        match client.send_json(request).await {
            Ok(_) => return Ok(attempt.saturating_add(1)),
            Err(norte_core::Error::Provider(provider)) if provider.status == Some(404) => {
                return Ok(attempt.saturating_add(1));
            }
            Err(error) if retryable_cleanup_error(&error) && attempt < 4 => {
                tokio::time::sleep(Duration::from_secs(1_u64 << attempt)).await;
            }
            Err(error) => return Err(error),
        }
    }
    Err(norte_core::Error::Other(
        "conversation cleanup attempts exhausted".into(),
    ))
}

pub(super) fn remember_cleanup_id(id: &str) -> Result<Option<PathBuf>, Box<dyn Error>> {
    let Some(path) = std::env::var_os("NORTE_SUBQ_CONTEXT_CLEANUP_ID_FILE") else {
        return Ok(None);
    };
    let path = PathBuf::from(path);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    writeln!(file, "{id}")?;
    file.sync_all()?;
    Ok(Some(path))
}

pub(super) fn read_cleanup_id(path: &PathBuf) -> Result<String, Box<dyn Error>> {
    let mut id = String::new();
    OpenOptions::new()
        .read(true)
        .open(path)?
        .read_to_string(&mut id)?;
    let id = id.trim();
    if !id.starts_with("conv_")
        || id.len() <= "conv_".len()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err("cleanup identifier file did not contain a valid conversation id".into());
    }
    Ok(id.to_owned())
}

pub(super) fn forget_cleanup_id(path: Option<PathBuf>) -> Result<(), Box<dyn Error>> {
    if let Some(path) = path {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

fn retryable_cleanup_error(error: &norte_core::Error) -> bool {
    // A code-less 403 is ambiguous; give recently persisted responses a short,
    // bounded chance to become deletable without retrying named permanent denials.
    if let norte_core::Error::Provider(provider) = error {
        if provider.status == Some(403) && provider.code.is_none() {
            return true;
        }
    }
    matches!(
        error.provider_kind(),
        Some(
            ProviderErrorKind::RateLimited
                | ProviderErrorKind::ModelOverloaded
                | ProviderErrorKind::ServerError
                | ProviderErrorKind::Transport
        )
    )
}

pub(super) fn error_class(error: &norte_core::Error) -> &'static str {
    match error.provider_kind() {
        Some(ProviderErrorKind::RateLimited) => "rate_limited",
        Some(ProviderErrorKind::QuotaExceeded) => "quota_exceeded",
        Some(ProviderErrorKind::InvalidRequest) => "request_or_context_rejected",
        Some(ProviderErrorKind::Authentication | ProviderErrorKind::Permission) => {
            "authorization_rejected"
        }
        Some(ProviderErrorKind::ModelOverloaded) => "model_overloaded",
        Some(ProviderErrorKind::ServerError) => "provider_server_error",
        Some(ProviderErrorKind::Transport) => "transport_error",
        Some(ProviderErrorKind::Decode) => "decode_error",
        Some(ProviderErrorKind::NotFound) => "not_found",
        Some(ProviderErrorKind::ContentFilter) => "content_filtered",
        Some(ProviderErrorKind::Cancelled) => "cancelled",
        None if matches!(error, norte_core::Error::Cancelled) => "cancelled",
        None => "sdk_error",
        _ => "provider_error",
    }
}

pub(super) fn error_kind(error: &norte_core::Error) -> &'static str {
    match error.provider_kind() {
        Some(ProviderErrorKind::RateLimited) => "rate_limited",
        Some(ProviderErrorKind::QuotaExceeded) => "quota_exceeded",
        Some(ProviderErrorKind::InvalidRequest) => "invalid_request",
        Some(ProviderErrorKind::Authentication) => "authentication",
        Some(ProviderErrorKind::Permission) => "permission",
        Some(ProviderErrorKind::NotFound) => "not_found",
        Some(ProviderErrorKind::ContentFilter) => "content_filter",
        Some(ProviderErrorKind::ModelOverloaded) => "model_overloaded",
        Some(ProviderErrorKind::ServerError) => "server_error",
        Some(ProviderErrorKind::Transport) => "transport",
        Some(ProviderErrorKind::Decode) => "decode",
        Some(ProviderErrorKind::Cancelled) => "cancelled",
        None => "sdk_error",
        _ => "other",
    }
}

pub(super) fn error_status(error: &norte_core::Error) -> u16 {
    match error {
        norte_core::Error::Provider(provider) => provider.status.unwrap_or_default(),
        _ => 0,
    }
}

pub(super) fn error_code(error: &norte_core::Error) -> &'static str {
    let code = match error {
        norte_core::Error::Provider(provider) => provider.code.as_deref(),
        _ => None,
    };
    match code {
        Some("context_length_exceeded") => "context_length_exceeded",
        Some("rate_limit_exceeded") => "rate_limit_exceeded",
        Some("model_rejected_request") => "model_rejected_request",
        Some("model_not_allowed") => "model_not_allowed",
        Some("org_suspended") => "org_suspended",
        Some("insufficient_credits") => "insufficient_credits",
        Some("invalid_api_key") => "invalid_api_key",
        Some("model_backend_timeout") => "model_backend_timeout",
        Some("model_backend_unavailable") => "model_backend_unavailable",
        Some("model_backend_error") => "model_backend_error",
        Some("upstream_error") => "upstream_error",
        Some(_) => "other_provider_code",
        None => "none",
    }
}

pub(super) fn transport_retries(error: &norte_core::Error) -> u32 {
    match error {
        norte_core::Error::Provider(provider) => provider.transport_retries,
        _ => 0,
    }
}
