//! Decoding of the values a Messages stream event carries: citations and usage.

use norte_core::{
    Citation, CitationSource, Error, FinishReason, ProviderError, ProviderErrorKind, StreamEvent,
    Usage, VendorUsage,
};
use serde_json::Value;

/// Extracts the citations a text block already carries at its start.
pub(super) fn block_citations(index: u32, block: &Value) -> Vec<StreamEvent> {
    block
        .get("citations")
        .and_then(Value::as_array)
        .map(|citations| {
            citations
                .iter()
                .map(|citation| StreamEvent::Citation {
                    index,
                    citation: citation_of(citation),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Maps one vendor citation onto the neutral [`Citation`].
pub(super) fn citation_of(citation: &Value) -> Citation {
    Citation {
        source: citation_source(citation),
        title: norte_core::wire::opt_str(citation, "document_title")
            .or_else(|| norte_core::wire::opt_str(citation, "title"))
            .map(ToOwned::to_owned),
    }
}

/// Maps a vendor citation location onto the closest neutral source, falling back
/// to the verbatim payload for a location the neutral model does not structure.
pub(super) fn citation_source(citation: &Value) -> CitationSource {
    match norte_core::wire::opt_str(citation, "type").unwrap_or_default() {
        "char_location" => range_source(citation, "start_char_index", "end_char_index"),
        "page_location" => range_source(citation, "start_page_number", "end_page_number"),
        "content_block_location" => range_source(citation, "start_block_index", "end_block_index"),
        "search_result_location" => norte_core::wire::opt_str(citation, "source").map_or_else(
            || extension_source(citation),
            |url| CitationSource::Url(url.to_owned()),
        ),
        _ => extension_source(citation),
    }
}

pub(super) fn range_source(citation: &Value, start: &str, end: &str) -> CitationSource {
    let start = citation
        .get(start)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok());
    let end = citation
        .get(end)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok());
    match (start, end) {
        (Some(start), Some(end)) => CitationSource::Range { start, end },
        _ => extension_source(citation),
    }
}

pub(super) fn extension_source(citation: &Value) -> CitationSource {
    CitationSource::Extension {
        namespace: "anthropic".to_owned(),
        data: citation.clone(),
    }
}

/// Reads the vendor's usage object into the neutral counters, and keeps
/// everything the neutral vocabulary does not model in [`Usage::vendor`].
///
/// Anthropic reports `input_tokens` without the tokens served from or written
/// to the prompt cache; the neutral `input_tokens` is the whole prompt, as on
/// the other wires, so the two cache counters are folded into it.
///
/// `aliases` renames a counter the vendor spells its own way: the vendor name
/// is the key, the neutral one the value, and the renamed counter is claimed
/// like any other.
pub(super) fn usage_of_with(
    usage: &Value,
    aliases: Option<&std::collections::BTreeMap<String, String>>,
) -> Usage {
    let mut vendor = VendorUsage::new(usage);
    let mut renamed = Vec::new();
    if let Some(aliases) = aliases {
        for (vendor_name, neutral) in aliases {
            if let Some(value) = vendor.take(&[vendor_name.as_str()]) {
                renamed.push((neutral.clone(), value));
            }
        }
    }
    let mut mapped = usage_of_claimed(&mut vendor);
    for (neutral, value) in renamed {
        claim(&mut mapped, &neutral, value);
    }
    mapped.vendor = vendor.remainder();
    mapped
}

/// The counters this vocabulary models, claimed from `vendor`.
fn usage_of_claimed(vendor: &mut VendorUsage) -> Usage {
    let mut mapped = Usage::default();
    let input = vendor.take(&["input_tokens"]);
    let cache_read = vendor.take(&["cache_read_input_tokens"]);
    let cache_write = vendor.take(&["cache_creation_input_tokens"]);
    mapped.input_tokens = input.map(|input| {
        input
            .saturating_add(cache_read.unwrap_or(0))
            .saturating_add(cache_write.unwrap_or(0))
    });
    mapped.output_tokens = vendor.take(&["output_tokens"]);
    mapped.reasoning_tokens = vendor.take(&["output_tokens_details", "thinking_tokens"]);
    mapped.cache_read_tokens = cache_read;
    mapped.cache_write_tokens = cache_write;
    mapped
}

/// Writes `value` into the neutral counter `field` names, or into the extension
/// map when the vocabulary has no field by that name.
fn claim(usage: &mut Usage, field: &str, value: u64) {
    let slot = match field {
        "input_tokens" | "prompt_tokens" => &mut usage.input_tokens,
        "output_tokens" | "completion_tokens" => &mut usage.output_tokens,
        "reasoning_tokens" => &mut usage.reasoning_tokens,
        "cache_read_tokens" => &mut usage.cache_read_tokens,
        "cache_write_tokens" => &mut usage.cache_write_tokens,
        "audio_input_tokens" => &mut usage.audio_input_tokens,
        "audio_output_tokens" => &mut usage.audio_output_tokens,
        other => {
            usage.extension.insert(other.to_owned(), value);
            return;
        }
    };
    *slot = Some(value);
}

pub(super) fn finish_reason(reason: &str) -> FinishReason {
    match reason {
        "end_turn" | "stop_sequence" => FinishReason::Stop,
        "max_tokens" | "model_context_window_exceeded" => FinishReason::Length,
        "tool_use" => FinishReason::ToolCalls,
        "refusal" => FinishReason::Refusal,
        other => FinishReason::Other(other.to_owned()),
    }
}

/// The neutral tool name for a provider result block when the producing call is
/// not known (the call usually precedes it and supplies the real name).
pub(super) fn provider_result_tool(kind: &str) -> &str {
    match kind {
        "web_search_tool_result" => "web_search",
        "web_fetch_tool_result" => "web_fetch",
        "code_execution_tool_result" => "code_execution",
        "bash_code_execution_tool_result" => "bash_code_execution",
        "text_editor_code_execution_tool_result" => "text_editor_code_execution",
        "mcp_tool_result" => "mcp",
        other => other,
    }
}

pub(super) fn stream_error(value: &Value) -> Error {
    let error = value.get("error").unwrap_or(value);
    let message = norte_core::wire::opt_str(error, "message").unwrap_or("anthropic stream error");
    let kind = match norte_core::wire::opt_str(error, "type") {
        Some("overloaded_error") => ProviderErrorKind::ModelOverloaded,
        Some("api_error") => ProviderErrorKind::ServerError,
        Some("rate_limit_error") => ProviderErrorKind::RateLimited,
        Some("authentication_error") => ProviderErrorKind::Authentication,
        Some("permission_error") => ProviderErrorKind::Permission,
        Some("not_found_error") => ProviderErrorKind::NotFound,
        Some("request_too_large" | "invalid_request_error") => ProviderErrorKind::InvalidRequest,
        Some("content_filter") => ProviderErrorKind::ContentFilter,
        _ => ProviderErrorKind::Other,
    };
    let mut provider = ProviderError::new(kind, message.to_owned());
    if let Some(code) = norte_core::wire::opt_str(error, "type") {
        provider = provider.with_code(code.to_owned());
    }
    Error::provider(provider)
}

#[cfg(feature = "fuzz")]
use norte_core::Result;

#[cfg(feature = "fuzz")]
use crate::continuity::AnthropicContinuity;

#[cfg(feature = "fuzz")]
use super::decoder::Decoder;

/// A stateful entry point the `fuzz` crate drives with arbitrary `SSE` payloads.
///
/// Enabled by the `fuzz` feature. It is not part of the supported API.
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub struct FuzzMessages {
    decoder: Decoder,
}

#[cfg(feature = "fuzz")]
impl FuzzMessages {
    /// Creates a decoder bound to `continuity`.
    #[must_use]
    pub fn new(continuity: AnthropicContinuity) -> Self {
        Self {
            decoder: Decoder::new(continuity, &norte_http::Quirks::new()),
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
