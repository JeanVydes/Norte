//! Serialize scoped Responses requests for subsequent upload using the Files port.
use crate::responses::OpenAiResponses;
use norte_core::{
    Error, Model, Result,
    batch::{BatchBody, BatchItem},
};
use std::collections::BTreeSet;

#[derive(serde::Serialize)]
struct Row<'a, B> {
    custom_id: &'a str,
    method: &'a str,
    url: &'a str,
    body: B,
}

/// Encode correlated requests as `OpenAI` Batch input JSONL without sending them.
///
/// # Errors
///
/// Rejects an empty or oversized manifest, duplicate keys, model mismatches,
/// explicit streaming options, and requests the configured Responses adapter cannot encode.
pub fn responses_manifest(model: &OpenAiResponses, items: Vec<BatchItem>) -> Result<Vec<u8>> {
    responses_manifest_with_limit(model, items, 200_000_000)
}

/// Encode JSONL under a tighter host-provided byte budget, including newlines.
///
/// # Errors
/// Fails if either an individual host request or the complete wire body exceeds the budget.
pub fn responses_manifest_with_limit(
    model: &OpenAiResponses,
    items: Vec<BatchItem>,
    limit: usize,
) -> Result<Vec<u8>> {
    if !(1..=50_000).contains(&items.len()) {
        return Err(Error::InvalidInput(
            "expected 1..=50000 batch requests".into(),
        ));
    }
    let mut ids = BTreeSet::new();
    let mut bytes = BatchBody::new(limit.min(200_000_000));
    for item in items {
        if item.request.model != *model.reference() || !ids.insert(item.id.clone()) {
            return Err(Error::InvalidInput(
                "duplicate batch key or mismatched model".into(),
            ));
        }
        bytes.check_item(&item.request)?;
        let line = Row {
            custom_id: item.id.as_str(),
            method: "POST",
            url: super::BatchEndpoint::Responses.path(),
            body: model.batch_request(&item.request)?,
        };
        bytes.json(&line)?;
        bytes.literal(b"\n")?;
    }
    Ok(bytes.finish())
}
