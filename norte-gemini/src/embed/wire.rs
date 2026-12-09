//! The wire pieces of the `Gemini` embeddings surface: a part as a `Content`,
//! the usage counters and the resource name.

use norte_core::{
    EmbeddingUsage, Error, MediaPart, MediaSource, ModelRef, Part, Result, VendorUsage,
};
use serde_json::{Value, json};

/// One input as a Gemini `Content`: text parts and inline media, the two the
/// embeddings method accepts.
pub(super) fn content(parts: &[Part]) -> Result<Value> {
    let mut mapped = Vec::with_capacity(parts.len());
    for part in parts {
        match part {
            Part::Text(text) => mapped.push(json!({ "text": text.text })),
            Part::Refusal(refusal) => mapped.push(json!({ "text": refusal.text })),
            Part::Media(media) => mapped.push(media_part(media)?),
            other => {
                return Err(Error::InvalidInput(format!(
                    "gemini embeddings take text and media only, not {other:?}"
                )));
            }
        }
    }
    Ok(json!({ "parts": mapped }))
}

pub(super) fn media_part(media: &MediaPart) -> Result<Value> {
    match &media.source {
        MediaSource::Inline(bytes) => Ok(json!({
            "inlineData": {
                "mimeType": media.mime.as_str(),
                "data": norte_core::wire::base64_encode(bytes),
            }
        })),
        _ => Err(Error::InvalidInput(
            "gemini: a media part is still stored as a blob; configure a MediaAdapter".to_owned(),
        )),
    }
}

pub(super) fn decode_usage(value: &Value) -> EmbeddingUsage {
    let mut vendor = VendorUsage::new(value);
    let input_tokens = vendor.take(&["promptTokenCount"]);
    let mut usage = EmbeddingUsage::default();
    usage.input_tokens = input_tokens;
    usage.vendor = vendor.remainder();
    usage
}

/// The fully qualified `models/...` resource name the body requires.
pub(super) fn qualified(model: &ModelRef) -> String {
    let name = model.model.as_str();
    if name.starts_with("models/") {
        name.to_owned()
    } else {
        format!("models/{name}")
    }
}
