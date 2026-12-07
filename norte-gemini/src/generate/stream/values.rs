//! Decoding of the values a Gemini stream event carries: media, safety and usage.

use super::{
    BTreeMap, Error, LogprobAlternative, LogprobValue, MediaKind, MediaMetadata, MimeType,
    ProviderError, ProviderErrorKind, ProviderTool, Result, SafetyRating, StreamEvent,
    TokenLogprob, Usage, Value, VendorUsage, opt_str,
};

/// The neutral descriptor for Gemini's provider-executed code execution.
pub(super) fn provider_tool() -> ProviderTool {
    ProviderTool {
        namespace: "google".to_owned(),
        name: "code_execution".to_owned(),
    }
}

/// Media metadata for a part, carrying `videoMetadata` (clip offsets and frame
/// rate) in the metadata extension bag so it round-trips without a guess.
pub(super) fn media_metadata(part: &Value) -> MediaMetadata {
    let mut metadata = MediaMetadata::default();
    if let Some(video) = part.get("videoMetadata").filter(|value| !value.is_null()) {
        metadata
            .extension
            .insert("google.video_metadata".to_owned(), video.clone());
    }
    metadata
}

/// The URI of a citation source when nothing beyond the URI and title is
/// carried, so it maps losslessly onto a neutral `URL` citation.
pub(super) fn uri_only(source: &Value) -> Option<&str> {
    let extra = ["startIndex", "endIndex", "license", "publicationDate"]
        .iter()
        .any(|key| source.get(*key).is_some_and(|value| !value.is_null()));
    if extra {
        return None;
    }
    opt_str(source, "uri")
}

/// Surfaces a candidate's moderation labels verbatim (FR-ADP-3).
pub(super) fn safety_ratings(candidate: &Value, events: &mut Vec<StreamEvent>) {
    let Some(ratings) = candidate
        .get("safetyRatings")
        .and_then(Value::as_array)
        .filter(|ratings| !ratings.is_empty())
    else {
        return;
    };
    events.push(StreamEvent::SafetyRatings {
        ratings: ratings.iter().map(safety_rating).collect(),
    });
}

/// Maps one vendor safety rating, keeping every field the typed ones do not
/// cover (numeric scores included).
pub(super) fn safety_rating(value: &Value) -> SafetyRating {
    let typed = ["category", "probability", "severity", "blocked"];
    let mut extension = std::collections::BTreeMap::new();
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            if !typed.contains(&key.as_str()) {
                extension.insert(key.clone(), value.clone());
            }
        }
    }
    SafetyRating {
        category: opt_str(value, "category").unwrap_or_default().to_owned(),
        probability: opt_str(value, "probability").map(ToOwned::to_owned),
        severity: opt_str(value, "severity").map(ToOwned::to_owned),
        blocked: value
            .get("blocked")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        extension,
    }
}

/// Reads one chosen token and the top candidates the vendor reported for the
/// same position, keeping any unmodelled field verbatim. A position without a
/// token and a probability is dropped rather than guessed at.
pub(super) fn gemini_logprob(chosen: &Value, top: Option<&Value>) -> Option<TokenLogprob> {
    let logprob = LogprobValue::new(chosen.get("logProbability").and_then(Value::as_f64)?);
    let token = opt_str(chosen, "token")?.to_owned();
    let alternatives = top
        .and_then(|top| top.get("candidates"))
        .and_then(Value::as_array)
        .map(|candidates| candidates.iter().filter_map(alternative).collect())
        .unwrap_or_default();
    Some(TokenLogprob {
        token,
        logprob,
        bytes: None,
        alternatives,
        extension: extension_of(chosen, &["token", "logProbability"]),
    })
}

/// Reads one runner-up token from a vendor top list.
pub(super) fn alternative(value: &Value) -> Option<LogprobAlternative> {
    let logprob = LogprobValue::new(value.get("logProbability").and_then(Value::as_f64)?);
    let token = opt_str(value, "token")?.to_owned();
    Some(LogprobAlternative {
        token,
        logprob,
        bytes: None,
        extension: extension_of(value, &["token", "logProbability"]),
    })
}

/// Keeps the fields of a vendor object that the neutral vocabulary does not
/// model.
pub(super) fn extension_of(value: &Value, typed: &[&str]) -> BTreeMap<String, Value> {
    let mut extension = BTreeMap::new();
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            if !typed.contains(&key.as_str()) {
                extension.insert(key.clone(), value.clone());
            }
        }
    }
    extension
}

pub(super) fn mime_of(data: &Value) -> Result<MimeType> {
    MimeType::new(opt_str(data, "mimeType").unwrap_or("application/octet-stream"))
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

pub(super) fn usage_of(usage: &Value) -> Usage {
    let mut vendor = VendorUsage::new(usage);
    let mut mapped = Usage::default();
    mapped.input_tokens = vendor.take(&["promptTokenCount"]);
    mapped.output_tokens = vendor.take(&["candidatesTokenCount"]);
    mapped.reasoning_tokens = vendor.take(&["thoughtsTokenCount"]);
    mapped.cache_read_tokens = vendor.take(&["cachedContentTokenCount"]);
    mapped.vendor = vendor.remainder();
    mapped
}

pub(super) fn stream_error(error: &Value) -> Error {
    let message = opt_str(error, "message").unwrap_or("gemini stream error");
    let status = opt_str(error, "status");
    let code = error
        .get("code")
        .and_then(Value::as_u64)
        .and_then(|code| u16::try_from(code).ok());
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
    let mut provider = ProviderError::new(kind, message.to_owned());
    if let Some(status) = status {
        provider = provider.with_code(status.to_owned());
    }
    if let Some(code) = code {
        provider = provider.with_status(code);
    }
    if let Some(delay) = error
        .get("details")
        .and_then(Value::as_array)
        .and_then(|details| {
            details
                .iter()
                .find_map(|detail| detail.get("retryDelay").and_then(Value::as_str))
        })
        .and_then(norte_http::parse_retry_delay)
    {
        provider = provider.with_retry_after(delay);
    }
    Error::provider(provider)
}

/// A stateful entry point the `fuzz` crate drives with arbitrary `SSE` payloads.
///
/// Enabled by the `fuzz` feature. It is not part of the supported API.
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub struct FuzzGenerate {
    decoder: Decoder,
}

#[cfg(feature = "fuzz")]
impl FuzzGenerate {
    /// Creates a decoder bound to `continuity`.
    #[must_use]
    pub fn new(continuity: GeminiContinuity) -> Self {
        Self {
            decoder: Decoder::new(continuity),
        }
    }

    /// Decodes one raw `SSE` `data` payload.
    ///
    /// # Errors
    ///
    /// Returns a codec error for malformed input.
    pub fn decode(&mut self, data: &str) -> Result<Vec<StreamEvent>> {
        self.decoder.decode(data)
    }
}
