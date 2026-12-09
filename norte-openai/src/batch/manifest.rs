//! Native JSONL submission rows. Each adapter owns its body; the batch wire
//! owns correlation keys, native row selectors and the aggregate file envelope.
use std::collections::BTreeSet;

use super::BatchEndpoint;
use crate::{OpenAiChat, OpenAiEmbeddings, OpenAiResponses, moderation::OpenAiModerator};
use norte_core::{
    EmbeddingRequest, Error, Model, Result,
    batch::{BatchBody, BatchItem, ItemId},
    moderation::ModerationInput,
};
use serde::Serialize;

/// Documented native limits, independent of any smaller host cap.
const MAX_ROWS: usize = 50_000;
const MAX_EMBEDDING_INPUTS: usize = 50_000;
const MAX_BYTES: usize = 200_000_000;

#[derive(Serialize)]
struct Row<'a, B> {
    custom_id: &'a str,
    method: &'static str,
    url: &'static str,
    body: B,
}

struct Writer {
    body: BatchBody,
    target: BatchEndpoint,
    limit: usize,
}

impl Writer {
    fn put(&mut self, id: &ItemId, body: impl Serialize) -> Result<()> {
        self.body.json(&Row {
            custom_id: id.as_str(),
            method: "POST",
            url: self.target.path(),
            body,
        })?;
        self.body.literal(b"\n")
    }
}

fn manifest<R>(
    target: BatchEndpoint,
    items: Vec<BatchItem<R>>,
    limit: usize,
    mut encode: impl FnMut(&mut Writer, BatchItem<R>) -> Result<()>,
) -> Result<Vec<u8>> {
    if !(1..=MAX_ROWS).contains(&items.len()) {
        return Err(Error::InvalidInput(format!(
            "expected 1..={MAX_ROWS} batch requests"
        )));
    }
    let mut seen = BTreeSet::new();
    let limit = limit.min(MAX_BYTES);
    let mut writer = Writer {
        body: BatchBody::new(limit),
        target,
        limit,
    };
    for item in items {
        if !seen.insert(item.id.clone()) {
            return Err(Error::InvalidInput("duplicate batch key".into()));
        }
        encode(&mut writer, item)?;
    }
    Ok(writer.body.finish())
}

macro_rules! generation {
    ($default:ident, $bounded:ident, $adapter:ty, $endpoint:ident) => {
        #[doc = concat!("Encode correlated `", stringify!($endpoint), "` requests into a native Batch input file without sending it.")]
        ///
        /// # Errors
        /// Rejects mismatched models, duplicate keys, unencodable or streaming-only requests and oversized manifests.
        pub fn $default(model: &$adapter, items: Vec<BatchItem>) -> Result<Vec<u8>> {
            $bounded(model, items, MAX_BYTES)
        }

        #[doc = concat!("Encode `", stringify!($endpoint), "` JSONL rows under a possibly tighter host byte cap, including separators.")]
        ///
        /// # Errors
        /// Fails on invalid input, or when the checked host or wire representation exceeds the bound.
        pub fn $bounded(model: &$adapter, items: Vec<BatchItem>, limit: usize) -> Result<Vec<u8>> {
            manifest(BatchEndpoint::$endpoint, items, limit, |writer, item| {
                if &item.request.model != model.reference() {
                    return Err(Error::InvalidInput("batch request model mismatch".into()));
                }
                writer.body.check_item(&item.request)?;
                writer.put(&item.id, model.batch_request(&item.request)?)
            })
        }
    }
}

generation!(
    responses_manifest,
    responses_manifest_with_limit,
    OpenAiResponses,
    Responses
);
generation!(chat_manifest, chat_manifest_with_limit, OpenAiChat, Chat);

/// Encode native embeddings requests for a single bound model, without submitting them.
///
/// # Errors
/// Rejects invalid inputs, duplicates, excessive rows/bytes, or too many embedding inputs across the batch.
pub fn embeddings_manifest(
    model: &OpenAiEmbeddings,
    items: Vec<BatchItem<EmbeddingRequest>>,
) -> Result<Vec<u8>> {
    embeddings_manifest_with_limit(model, items, MAX_BYTES)
}

/// Encode embeddings JSONL under a tighter host-provided aggregate byte limit.
///
/// # Errors
/// Returns capability, input or limit errors before producing a file.
pub fn embeddings_manifest_with_limit(
    model: &OpenAiEmbeddings,
    items: Vec<BatchItem<EmbeddingRequest>>,
    limit: usize,
) -> Result<Vec<u8>> {
    let mut inputs = 0usize;
    manifest(BatchEndpoint::Embeddings, items, limit, |writer, item| {
        inputs = inputs.saturating_add(item.request.inputs.len());
        if inputs > MAX_EMBEDDING_INPUTS {
            return Err(Error::LimitExceeded {
                what: "embedding inputs across native batch".into(),
                limit: MAX_EMBEDDING_INPUTS,
            });
        }
        writer.body.check_item(&item.request)?;
        crate::request_extensions::reject_stream_options(
            &item.request.model,
            crate::WIRE_EMBEDDINGS,
            &item.request.extensions,
        )?;
        writer.put(&item.id, model.prepare_request(&item.request)?)
    })
}

/// Encode native moderation inputs using the moderator's bound model and image policy.
///
/// # Errors
/// Rejects input the actual moderator cannot encode, duplicate keys, or excessive rows/bytes.
pub fn moderation_manifest(
    model: &OpenAiModerator,
    items: Vec<BatchItem<ModerationInput>>,
) -> Result<Vec<u8>> {
    moderation_manifest_with_limit(model, items, MAX_BYTES)
}

/// Encode moderation JSONL under the lower host/SDK file limit, preserving the bound per-request budget.
///
/// # Errors
/// Returns validation or size errors before producing a file.
pub fn moderation_manifest_with_limit(
    model: &OpenAiModerator,
    items: Vec<BatchItem<ModerationInput>>,
    limit: usize,
) -> Result<Vec<u8>> {
    manifest(BatchEndpoint::Moderations, items, limit, |writer, item| {
        writer.put(&item.id, model.batch_request(item.request, writer.limit)?)
    })
}
