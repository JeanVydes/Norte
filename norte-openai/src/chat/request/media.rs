//! Media parts as the `Chat Completions` wire accepts them.
//!
//! Each kind has its own block and its own source rules: an image is inline
//! bytes or a URL, audio is inline only and in two formats, a document is inline
//! bytes or an uploaded file id. What a kind cannot express is a typed error,
//! never a dropped part.

use norte_core::wire::{base64_encode, data_url};
use norte_core::{Error, MediaKind, MediaPart, MediaSource, Result};
use norte_http::{Quirk, Quirks};

use super::super::types::{AudioFormat, ContentBlock, FileData, ImageUrl, InputAudio};

/// One media part as a content block.
///
/// `quirks` says whether the wire takes inline bytes at all: a vendor that only
/// accepts uploaded files declares [`Quirk::MediaByReference`], and then inline
/// bytes are a typed error instead of a request it would reject.
pub(super) fn media_block(media: &MediaPart, quirks: &Quirks) -> Result<ContentBlock> {
    if quirks.contains(&Quirk::MediaByReference) && matches!(media.source, MediaSource::Inline(_)) {
        return Err(Error::InvalidInput(
            "openai chat: this wire takes media by reference, not inline bytes".to_owned(),
        ));
    }
    match media.kind {
        MediaKind::Image => image_block(media),
        MediaKind::Audio => audio_block(media),
        MediaKind::Document => file_block(media),
        _ => Err(Error::InvalidInput(
            "openai chat: only image, audio and document media are supported on this wire"
                .to_owned(),
        )),
    }
}

fn image_block(media: &MediaPart) -> Result<ContentBlock> {
    let url = match &media.source {
        MediaSource::Inline(bytes) => data_url(media.mime.as_str(), bytes),
        MediaSource::Url(url) => url.clone(),
        _ => {
            return Err(Error::InvalidInput(
                "openai chat: image must be inline bytes or a URL".to_owned(),
            ));
        }
    };
    Ok(ContentBlock::ImageUrl {
        image_url: ImageUrl { url },
    })
}

/// Audio input is carried inline as `input_audio`; the vendor accepts only the
/// `wav` and `mp3` formats, so any other audio MIME type is a typed error.
fn audio_block(media: &MediaPart) -> Result<ContentBlock> {
    let MediaSource::Inline(bytes) = &media.source else {
        return Err(Error::InvalidInput(
            "openai chat: audio must be inline bytes".to_owned(),
        ));
    };
    Ok(ContentBlock::InputAudio {
        input_audio: InputAudio {
            data: base64_encode(bytes),
            format: audio_format(media)?,
        },
    })
}

fn audio_format(media: &MediaPart) -> Result<AudioFormat> {
    match media.mime.as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" => Ok(AudioFormat::Wav),
        "audio/mpeg" | "audio/mp3" => Ok(AudioFormat::Mp3),
        other => Err(Error::InvalidInput(format!(
            "openai chat: unsupported audio format {other}"
        ))),
    }
}

/// Documents travel as a `file` part; the vendor accepts inline data or an
/// uploaded file id, but not a bare URL.
fn file_block(media: &MediaPart) -> Result<ContentBlock> {
    let (file_data, file_id) = match &media.source {
        MediaSource::Inline(bytes) => (Some(data_url(media.mime.as_str(), bytes)), None),
        MediaSource::ProviderFile(reference) => (None, Some(reference.reference.id.clone())),
        _ => {
            return Err(Error::InvalidInput(
                "openai chat: document must be inline bytes or a provider file".to_owned(),
            ));
        }
    };
    Ok(ContentBlock::File {
        file: FileData {
            filename: filename(media),
            file_data,
            file_id,
        },
    })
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
