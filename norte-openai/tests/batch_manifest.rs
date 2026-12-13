//! Compare native batch rows with the same adapter's actual POST on a loopback socket.
use std::{num::NonZeroUsize, sync::Arc};

use norte_core::{
    EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, Error, GenerationCapabilities,
    Message, Modality, ModalityLimits, Model, ModelRef, ModelRequest, Part, Result,
    batch::{BatchItem, ItemId},
    moderation::{ModerationInput, ModerationPart, Moderator},
};
use norte_http::{
    Endpoint, HttpClient, ServiceBinding, VendorProfile, ported::binding::JsonBinding,
};
use norte_openai::{
    OpenAiChat, OpenAiEmbeddings,
    batch::{
        chat_manifest, chat_manifest_with_limit, embeddings_manifest, moderation_manifest,
        moderation_manifest_with_limit,
    },
    moderation::OpenAiModerator,
    presets::{chat, embeddings},
};
use norte_testing::files_server::{Answer, Server};
use serde_json::{Value, json};

fn item<R>(id: &str, request: R) -> Result<BatchItem<R>> {
    Ok(BatchItem {
        id: ItemId::new(id)?,
        request,
    })
}

fn host_model(profile: &VendorProfile) -> Result<ModelRef> {
    Ok(ModelRef::new(
        profile.provider().clone(),
        "host-selected".parse()?,
    ))
}

fn chat_profile() -> Result<VendorProfile> {
    VendorProfile::builder()
        .preset(chat()?)
        .auth(norte_http::AuthScheme::bearer("test"))
        .build()
}

fn embeddings_profile() -> Result<VendorProfile> {
    VendorProfile::builder()
        .preset(embeddings()?)
        .auth(norte_http::AuthScheme::bearer("test"))
        .build()
}

fn row(bytes: &[u8], selector: &str) -> Result<Value> {
    #[derive(serde::Deserialize)]
    struct ObservedRow {
        custom_id: String,
        method: String,
        url: String,
        body: Value,
    }
    let payload = bytes
        .strip_suffix(b"\n")
        .ok_or_else(|| Error::Codec("missing JSONL newline".into()))?;
    assert!(!payload.contains(&b'\n'));
    let line: ObservedRow = serde_json::from_slice(payload)?;
    assert_eq!(line.custom_id, "row");
    assert_eq!(line.method, "POST");
    assert_eq!(line.url, selector);
    Ok(line.body)
}
#[path = "batch_manifest/chat.rs"]
mod chat;
#[path = "batch_manifest/embeddings.rs"]
mod embeddings;
#[path = "batch_manifest/moderation.rs"]
mod moderation;
