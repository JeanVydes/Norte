//! How a media part becomes a `Converse` media block.
//!
//! The neutral part says where its bytes are (inline, a blob, a URL, a provider
//! file); `Converse` takes inline bytes or an `S3` location. So the mapping is
//! explicit about what it can and cannot express: inline bytes travel as
//! base64, an `S3` URL as its location, and anything else is a typed error
//! rather than a silent omission.

use norte_core::{Error, MediaKind, MediaPart, MediaSource, ModelRef, Result};

use super::super::types::messages::{
    ContentBlock, Media, MediaKind as WireMediaKind, MediaSource as WireSource, S3Location,
};

/// The format name of a media type, which is its subtype: `image/png` is `png`.
fn format_of(mime: &str) -> Result<String> {
    let (_, subtype) = mime.split_once('/').ok_or_else(|| {
        Error::InvalidInput(format!("bedrock: media type `{mime}` is not type/subtype"))
    })?;
    let format = subtype.split(';').next().unwrap_or(subtype).trim();
    if format.is_empty() {
        return Err(Error::InvalidInput(format!(
            "bedrock: media type `{mime}` has no subtype"
        )));
    }
    Ok(format.to_ascii_lowercase())
}

/// One media part as the block the wire takes, with its kind.
///
///
/// # Errors
///
/// Returns a capability error when the source has no representation on this
/// wire (a blob the host did not resolve, a provider file), and an input error
/// when the media type is not one.
pub(crate) fn media_block(model: &ModelRef, media: &MediaPart) -> Result<ContentBlock> {
    let kind = match media.kind {
        MediaKind::Image => WireMediaKind::Image,
        MediaKind::Document => WireMediaKind::Document,
        MediaKind::Video => WireMediaKind::Video,
        MediaKind::Audio => WireMediaKind::Audio,
        other => {
            return Err(Error::Capability {
                model: model.clone(),
                feature: format!("media kind {other:?}"),
            });
        }
    };
    let source = match &media.source {
        MediaSource::Inline(bytes) => WireSource::Bytes(norte_core::wire::base64_encode(bytes)),
        MediaSource::Url(url) if url.starts_with("s3://") => {
            WireSource::S3Location(S3Location { uri: url.clone() })
        }
        MediaSource::Url(url) => {
            return Err(Error::InvalidInput(format!(
                "bedrock: media URL `{url}` is not an S3 location the service can read"
            )));
        }
        MediaSource::Blob(_) | MediaSource::ProviderFile(_) => {
            return Err(Error::Capability {
                model: model.clone(),
                feature: "a media reference the converse wire cannot express".to_owned(),
            });
        }
        _ => {
            return Err(Error::Capability {
                model: model.clone(),
                feature: "an unknown media source".to_owned(),
            });
        }
    };
    let name = (kind == WireMediaKind::Document).then(|| "document".to_owned());
    Ok(ContentBlock::media(
        kind,
        Media {
            format: format_of(media.mime.as_str())?,
            source,
            name,
        },
    ))
}

#[cfg(test)]
mod tests {
    use norte_core::MimeType;

    use super::*;

    fn model() -> ModelRef {
        ModelRef::new(
            "bedrock".parse().expect("provider"),
            "anthropic.claude-3".parse().expect("model"),
        )
    }

    fn part(mime: &str, source: MediaSource) -> MediaPart {
        let kind = if mime.starts_with("image/") {
            MediaKind::Image
        } else {
            MediaKind::Document
        };
        MediaPart::new(kind, source, MimeType::new(mime).expect("mime"))
    }

    #[test]
    fn inline_bytes_travel_as_base64() {
        let block = media_block(
            &model(),
            &part("image/png", MediaSource::Inline(b"\x89PNG".to_vec())),
        )
        .expect("block");
        let ContentBlock::Image(image) = block else {
            panic!("a png is an image block");
        };
        assert_eq!(image.image.format, "png");
        assert!(matches!(image.image.source, WireSource::Bytes(_)));
    }

    #[test]
    fn an_s3_url_is_a_location_and_anything_else_is_refused() {
        let block = media_block(
            &model(),
            &part(
                "application/pdf",
                MediaSource::Url("s3://bucket/a.pdf".to_owned()),
            ),
        )
        .expect("block");
        let ContentBlock::Document(document) = block else {
            panic!("a pdf is a document block");
        };
        assert!(matches!(
            document.document.source,
            WireSource::S3Location(_)
        ));

        let error = media_block(
            &model(),
            &part(
                "image/png",
                MediaSource::Url("https://example.test/a.png".to_owned()),
            ),
        )
        .expect_err("not s3");
        assert!(error.to_string().contains("S3"), "{error}");
    }

    #[test]
    fn a_blob_the_host_did_not_resolve_is_a_capability_error() {
        let error = media_block(
            &model(),
            &part("image/png", MediaSource::Blob(norte_core::BlobId::of(b"x"))),
        )
        .expect_err("unresolved");
        assert!(error.to_string().contains("media"), "{error}");
    }
}
