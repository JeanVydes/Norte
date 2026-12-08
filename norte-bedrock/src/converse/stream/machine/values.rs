//! What one frame says about usage, citations and why the model stopped.

use norte_core::{Citation, CitationSource, FinishReason};

/// The neutral reason for a Bedrock `stopReason`.
///
/// The wire says `tool_use` itself, so a tool call seen earlier in the stream
/// never turns another reason into `ToolCalls`: a stream that hit its limit
/// with a half-written call is a length stop, not a valid call.
pub(crate) fn finish_reason(reason: Option<&str>) -> FinishReason {
    match reason {
        Some("end_turn" | "stop_sequence") => FinishReason::Stop,
        Some("tool_use") => FinishReason::ToolCalls,
        Some("max_tokens" | "model_context_window_exceeded") => FinishReason::Length,
        Some("guardrail_intervened" | "content_filtered") => FinishReason::ContentFilter,
        Some(other) => FinishReason::Other(other.to_owned()),
        // No `messageStop` was read, which is a truncation the pipeline reports
        // before this is ever called.
        None => FinishReason::Other("no stop reason".to_owned()),
    }
}

/// Maps a vendor citation onto the neutral one.
///
/// A Bedrock citation names the document it came from, where in it, and
/// sometimes a URL; what the neutral model does not structure is kept whole
/// under this wire's namespace rather than guessed at.
pub(crate) fn citation_of(value: &serde_json::Value) -> Citation {
    let title = value
        .get("title")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned);
    let source = value
        .get("url")
        .and_then(serde_json::Value::as_str)
        .map_or_else(
            || CitationSource::Extension {
                namespace: "bedrock".to_owned(),
                data: value.clone(),
            },
            |url| CitationSource::Url(url.to_owned()),
        );
    Citation { source, title }
}
