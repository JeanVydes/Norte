//! What the `Responses` envelope says outside its items: the model it resolved,
//! the citations it attached, and the usage it counted.
//!
//! Each is read from the vendor object into the neutral vocabulary; anything
//! the vocabulary does not model is kept verbatim in [`Usage::vendor`].

use norte_core::{Citation, CitationSource, ProviderId, Usage, VendorUsage};
use serde_json::Value;

/// The metadata event a `response.created` carries.
pub(crate) fn response_model_metadata(value: &Value) -> Vec<norte_core::StreamEvent> {
    let response = value.get("response").unwrap_or(value);
    let model = norte_core::wire::opt_str(response, "model").filter(|model| !model.is_empty());
    let id = norte_core::wire::opt_str(response, "id").filter(|id| !id.is_empty());
    let conversation_id = response
        .get("conversation")
        .and_then(|conversation| norte_core::wire::opt_str(conversation, "id"))
        .filter(|id| !id.is_empty());
    if model.is_none() && id.is_none() && conversation_id.is_none() {
        return Vec::new();
    }
    vec![norte_core::StreamEvent::ResponseMetadata {
        http_status: None,
        retry_count: None,
        resolved_model: model.map(ToOwned::to_owned),
        provider_request_id: None,
        provider_response_id: id.map(ToOwned::to_owned),
        provider_conversation_id: conversation_id.map(ToOwned::to_owned),
    }]
}

/// Maps one output-text annotation onto the neutral [`Citation`].
pub(super) fn citation_of(annotation: &Value) -> Citation {
    match norte_core::wire::opt_str(annotation, "type").unwrap_or_default() {
        "url_citation" => Citation {
            source: norte_core::wire::opt_str(annotation, "url").map_or_else(
                || extension_citation(annotation),
                |url| CitationSource::Url(url.to_owned()),
            ),
            title: norte_core::wire::opt_str(annotation, "title").map(ToOwned::to_owned),
        },
        "file_citation" | "container_file_citation" | "file_path" => file_citation(annotation),
        _ => Citation {
            source: extension_citation(annotation),
            title: None,
        },
    }
}

fn file_citation(annotation: &Value) -> Citation {
    let title = norte_core::wire::opt_str(annotation, "filename").map(ToOwned::to_owned);
    if let (Some(file_id), Ok(provider)) = (
        norte_core::wire::opt_str(annotation, "file_id"),
        ProviderId::new("openai"),
    ) {
        Citation {
            source: CitationSource::ProviderFile {
                provider,
                file_id: file_id.to_owned(),
            },
            title,
        }
    } else {
        Citation {
            source: extension_citation(annotation),
            title,
        }
    }
}

/// A vendor citation the neutral model does not structure, kept whole.
fn extension_citation(annotation: &Value) -> CitationSource {
    CitationSource::Extension {
        namespace: "openai".to_owned(),
        data: annotation.clone(),
    }
}

/// Reads the vendor's usage object into the neutral counters.
pub(super) fn usage_of(response: &Value) -> Usage {
    let Some(usage) = response.get("usage") else {
        return Usage::default();
    };
    let mut vendor = VendorUsage::new(usage);
    let mut mapped = Usage::default();
    mapped.input_tokens = vendor.take(&["input_tokens"]);
    mapped.output_tokens = vendor.take(&["output_tokens"]);
    mapped.reasoning_tokens = vendor.take(&["output_tokens_details", "reasoning_tokens"]);
    mapped.cache_read_tokens = vendor.take(&["input_tokens_details", "cached_tokens"]);
    mapped.cache_write_tokens = vendor.take(&["input_tokens_details", "cache_write_tokens"]);
    mapped.vendor = vendor.remainder();
    mapped
}
