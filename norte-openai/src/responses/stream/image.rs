//! Image output of the `Responses` stream.
//!
//! A generated image arrives whole: the item carries the base64 bytes and the
//! size the vendor rendered them at. It becomes one media part with its
//! metadata already known, and a single final chunk.

use base64::Engine as _;
use norte_core::{Error, MediaKind, MediaMetadata, MimeType, Result, StreamEvent};
use serde_json::Value;

/// The media events of one image item, or none when it carries no result.
///
/// # Errors
///
/// Returns a codec error when the payload is not valid base64 or the MIME type
/// is not one this module names.
pub(super) fn image_output(index: u32, item: &Value) -> Result<Vec<StreamEvent>> {
    let Some(encoded) = norte_core::wire::opt_str(item, "result") else {
        return Ok(Vec::new());
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| Error::Codec(format!("openai image output: {error}")))?;
    let mut metadata = MediaMetadata::default();
    if let Some(size) = norte_core::wire::opt_str(item, "size") {
        let (width, height) = parse_size(size);
        metadata.width = width;
        metadata.height = height;
    }
    Ok(vec![
        StreamEvent::MediaStart {
            index,
            kind: MediaKind::Image,
            mime: MimeType::new("image/png")?,
            metadata: metadata.clone(),
        },
        StreamEvent::MediaChunk {
            index,
            bytes,
            last: true,
        },
    ])
}

/// The width and height of a `WxH` size, each only when it parses.
fn parse_size(size: &str) -> (Option<u32>, Option<u32>) {
    let Some((width, height)) = size.split_once('x') else {
        return (None, None);
    };
    (width.trim().parse().ok(), height.trim().parse().ok())
}
