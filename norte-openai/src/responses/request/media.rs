//! Media parts as the `Responses` wire accepts them.
//!
//! An image travels as an `input_image`, any other media as an `input_file`,
//! and each accepts inline bytes, a URL or a vendor file id. A source the wire
//! cannot name is a typed error, never a dropped part.

use norte_core::{Error, MediaKind, MediaPart, MediaSource, Result};

use super::super::types::{ContentBlock, InputBlock};

/// One media part as a content block.
pub(super) fn media_block(media: &MediaPart) -> Result<ContentBlock> {
    if matches!(media.kind, MediaKind::Image) {
        image_block(media)
    } else {
        file_block(media)
    }
}

fn image_block(media: &MediaPart) -> Result<ContentBlock> {
    let (image_url, file_id) = match &media.source {
        MediaSource::Inline(bytes) => (
            Some(norte_core::wire::data_url(media.mime.as_str(), bytes)),
            None,
        ),
        MediaSource::Url(url) => (Some(url.clone()), None),
        MediaSource::ProviderFile(reference) => (None, Some(reference.reference.id.clone())),
        _ => return Err(unresolved_media()),
    };
    Ok(ContentBlock::Input(InputBlock::InputImage {
        image_url,
        file_id,
    }))
}

fn file_block(media: &MediaPart) -> Result<ContentBlock> {
    let (file_data, file_url, file_id) = match &media.source {
        MediaSource::Inline(bytes) => (
            Some(norte_core::wire::data_url(media.mime.as_str(), bytes)),
            None,
            None,
        ),
        MediaSource::Url(url) => (None, Some(url.clone()), None),
        MediaSource::ProviderFile(reference) => (None, None, Some(reference.reference.id.clone())),
        _ => return Err(unresolved_media()),
    };
    Ok(ContentBlock::Input(InputBlock::InputFile {
        filename: filename(media),
        file_data,
        file_url,
        file_id,
    }))
}

/// The name the vendor records for an inline document: the MIME subtype, which
/// is all a part carries.
fn filename(media: &MediaPart) -> String {
    let subtype = media
        .mime
        .as_str()
        .split_once('/')
        .map_or("bin", |(_, subtype)| subtype);
    let subtype = subtype.split([';', '+']).next().unwrap_or("bin");
    format!("upload.{subtype}")
}

fn unresolved_media() -> Error {
    Error::InvalidInput(
        "openai: a media part is still stored as a blob; configure a MediaAdapter".to_owned(),
    )
}
