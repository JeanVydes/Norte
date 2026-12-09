//! A borrowed source for wires that represent media as one URL field.
use super::{MediaKind, MediaPart, MediaSource, MimeType};
use crate::{Error, ProviderId, Result};

/// Only the two source forms encodable in a URL-valued field. A blob ID or
/// provider file cannot be rendered as one without a separate resolution step.
#[derive(Clone, Copy)]
pub enum UrlSource<'a> {
    /// A data URL carries these bytes under their declared media type.
    Inline(&'a MimeType, &'a [u8]),
    /// A remote reference, validated by the wire before encoding.
    Remote(&'a str),
}

impl<'a> UrlSource<'a> {
    /// Select a nonempty inline image or a remote reference for image evidence.
    /// This is an opt-in wire restriction, not a rule for every media input.
    ///
    /// # Errors
    /// Rejects non-image parts or MIME types and unsupported source forms.
    pub fn image(part: &'a MediaPart, provider: &ProviderId) -> Result<Self> {
        if part.kind != MediaKind::Image || !part.mime.as_str().starts_with("image/") {
            return Err(Error::InvalidInput("expected an image".into()));
        }
        match &part.source {
            MediaSource::Inline(bytes) if !bytes.is_empty() => Ok(Self::Inline(&part.mime, bytes)),
            MediaSource::Url(url) => Ok(Self::Remote(url)),
            _ => Err(Error::Unsupported {
                what: "image source; supply inline bytes or an HTTP(S) URL".into(),
                provider: provider.clone(),
            }),
        }
    }
}
