//! Mapping native Generate response values onto neutral events.
use crate::generate::output::{
    Rating,
    metadata::{Alternatives, Token},
};
use norte_core::{
    Error, LogprobAlternative, LogprobValue, MediaKind, ProviderError, ProviderErrorKind,
    ProviderTool, SafetyRating, StreamEvent, TokenLogprob,
};
use serde_json::Value;
use std::collections::BTreeMap;
/// The neutral descriptor for Gemini's provider-executed code execution.
pub(super) fn provider_tool() -> ProviderTool {
    ProviderTool {
        namespace: "google".to_owned(),
        name: "code_execution".to_owned(),
    }
}

pub(super) fn safety_ratings(ratings: &[Rating], events: &mut Vec<StreamEvent>) {
    if !ratings.is_empty() {
        events.push(StreamEvent::SafetyRatings {
            ratings: ratings
                .iter()
                .map(|r| {
                    let mut extension: BTreeMap<String, Value> =
                        r.extra.clone().into_iter().collect();
                    for (k, v) in [
                        ("probabilityScore", r.probability_score),
                        ("severityScore", r.severity_score),
                    ] {
                        if let Some(v) = v {
                            extension.insert(k.to_owned(), v.into());
                        }
                    }
                    SafetyRating {
                        category: r.category.clone(),
                        probability: r.probability.clone(),
                        severity: r.severity.clone(),
                        blocked: r.blocked.unwrap_or(false),
                        extension,
                    }
                })
                .collect(),
        });
    }
}
fn alternative(token: &Token) -> Option<LogprobAlternative> {
    let mut extension: BTreeMap<String, Value> = token.extra.clone().into_iter().collect();
    if let Some(id) = token.token_id {
        extension.insert("tokenId".into(), id.into());
    }
    Some(LogprobAlternative {
        token: token.token.clone()?,
        logprob: LogprobValue::new(token.log_probability?),
        bytes: None,
        extension,
    })
}
pub(super) fn gemini_logprob(chosen: &Token, top: Option<&Alternatives>) -> Option<TokenLogprob> {
    let chosen = alternative(chosen)?;
    Some(TokenLogprob {
        token: chosen.token,
        logprob: chosen.logprob,
        bytes: None,
        extension: chosen.extension,
        alternatives: top
            .into_iter()
            .flat_map(|top| &top.candidates)
            .filter_map(alternative)
            .collect(),
    })
}
pub(super) fn media_kind(mime: &str) -> MediaKind {
    if mime.starts_with("image/") {
        MediaKind::Image
    } else if mime.starts_with("audio/") {
        MediaKind::Audio
    } else if mime.starts_with("video/") {
        MediaKind::Video
    } else {
        MediaKind::Document
    }
}

#[derive(serde::Deserialize)]
pub(super) struct RpcError {
    message: Option<String>,
    status: Option<String>,
    code: Option<u16>,
    #[serde(default)]
    details: Vec<RetryDetail>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetryDetail {
    retry_delay: Option<String>,
}
pub(super) fn stream_error(error: RpcError) -> Error {
    let message = error
        .message
        .unwrap_or_else(|| "gemini stream error".into());
    let status = error.status.as_deref();
    let code = error.code;
    let kind = match (status, code) {
        (Some("RESOURCE_EXHAUSTED"), _) | (_, Some(429)) => ProviderErrorKind::RateLimited,
        (Some("UNAVAILABLE"), _) => ProviderErrorKind::ModelOverloaded,
        (Some("INTERNAL"), _) | (_, Some(500..=599)) => ProviderErrorKind::ServerError,
        (Some("INVALID_ARGUMENT" | "FAILED_PRECONDITION"), _) => ProviderErrorKind::InvalidRequest,
        (Some("UNAUTHENTICATED"), _) => ProviderErrorKind::Authentication,
        (Some("PERMISSION_DENIED"), _) => ProviderErrorKind::Permission,
        (Some("NOT_FOUND"), _) => ProviderErrorKind::NotFound,
        _ => ProviderErrorKind::Other,
    };
    let mut provider = ProviderError::new(kind, message);
    if let Some(status) = status {
        provider = provider.with_code(status.to_owned());
    }
    if let Some(code) = code {
        provider = provider.with_status(code);
    }
    if let Some(delay) = error
        .details
        .iter()
        .find_map(|d| d.retry_delay.as_deref())
        .and_then(norte_http::parse_retry_delay)
    {
        provider = provider.with_retry_after(delay);
    }
    Error::provider(provider)
}
