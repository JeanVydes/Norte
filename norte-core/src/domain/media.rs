mod url;
pub use url::UrlSource;

use std::fmt::{Display, Formatter};
use std::str::FromStr;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::codec;
use crate::error::{Error, Result};
use crate::files::ProviderFileRef;
use crate::id::BlobId;

/// The four media part families the domain models explicitly. Anything else is
/// expected to travel as an extension part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MediaKind {
    /// An image.
    Image,
    /// Audio.
    Audio,
    /// Video.
    Video,
    /// A document, such as a PDF.
    Document,
}

/// A validated media type (`type/subtype`), never a free-form string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MimeType(String);

impl MimeType {
    /// Validates a `type/subtype` media type.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] when the value is not a valid MIME type.
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        let valid = value.len() <= 255
            && value.split_once('/').is_some_and(|(kind, subtype)| {
                !kind.is_empty()
                    && !subtype.is_empty()
                    && kind
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
                    && subtype
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '+' | '_'))
            });
        if valid {
            Ok(Self(value))
        } else {
            Err(Error::InvalidInput(format!("mime type: {value}")))
        }
    }

    /// The media type as written, `type/subtype`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for MimeType {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for MimeType {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        Self::new(value)
    }
}

impl Serialize for MimeType {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for MimeType {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

/// A provider file as media keeps it: where the remote file is, and what
/// media needs to keep working after it expires.
///
/// The remote identity itself is [`ProviderFileRef`], which is shared with the
/// provider-file capability; the expiration and the fallback bytes are media's
/// own business, because only media decides when to revive a reference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaFile {
    /// The remote file it points at.
    pub reference: ProviderFileRef,
    /// When the reference stops being usable, where the provider says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
    /// Durable fallback for the file's bytes, so an expired reference can be
    /// revived without the vendor (FR-PART-4). Absent means the bytes are gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<BlobId>,
}

impl MediaFile {
    /// Whether the reference has expired at `now`.
    #[must_use]
    pub fn is_expired(&self, now: Timestamp) -> bool {
        self.expires_at.is_some_and(|expires_at| expires_at <= now)
    }
}

/// Where a media part's bytes live.
///
/// Adjacently tagged and not internally: an internally tagged enum cannot hold a
/// variant whose payload is not a map, and three of the four are a string or the
/// bytes themselves, so `tag = "source"` alone made every one of them
/// unserializable — a session holding an image failed at the commit with
/// "cannot serialize tagged newtype variant". `content = "value"` puts the
/// payload under its own key, which is the shape serde writes and reads for a
/// newtype variant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "source", content = "value")]
#[non_exhaustive]
pub enum MediaSource {
    /// Bytes held in the blob store.
    Blob(BlobId),
    /// A URL the provider fetches itself.
    Url(String),
    /// A file the provider already holds.
    ProviderFile(MediaFile),
    /// The bytes themselves, base64 in JSON.
    #[serde(with = "codec::bytes_base64")]
    Inline(Vec<u8>),
}

/// Descriptive fields a media part may carry. Every one is optional: a source
/// that reports none is still a valid part.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MediaMetadata {
    /// Length in milliseconds, for audio and video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Pixel width, for images and video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Pixel height, for images and video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// A transcript the provider produced for audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    /// Anything else the provider sent, under its own key.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub extension: std::collections::BTreeMap<String, Value>,
}

/// One piece of media in a message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaPart {
    /// The kind of media.
    pub kind: MediaKind,
    /// Where the bytes live.
    pub source: MediaSource,
    /// The media type.
    pub mime: MimeType,
    /// The descriptive fields.
    #[serde(default)]
    pub metadata: MediaMetadata,
}

impl MediaPart {
    /// A media part with no metadata.
    #[must_use]
    pub fn new(kind: MediaKind, source: MediaSource, mime: MimeType) -> Self {
        Self {
            kind,
            source,
            mime,
            metadata: MediaMetadata::default(),
        }
    }

    /// Inline payload size in bytes, when the bytes travel with the part.
    #[must_use]
    pub fn inline_len(&self) -> usize {
        match &self.source {
            MediaSource::Inline(bytes) => bytes.len(),
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::domain::message::Message;
    use crate::domain::part::Part;
    use crate::domain::role::Role;
    use crate::id::ProviderId;

    #[test]
    fn mime_types_are_validated() {
        assert!(MimeType::new("image/png").is_ok());
        assert!(MimeType::new("audio/wav").is_ok());
        assert!(MimeType::new("image").is_err());
        assert!(MimeType::new("image/").is_err());
        assert!(MimeType::new("/png").is_err());
        assert!(MimeType::new("image/png; charset=utf-8").is_err());
    }

    /// Every source survives the JSON round-trip a store puts a node through.
    ///
    /// A session's media parts are written to a JSON column and read back, so a
    /// source that cannot be serialized is a session that cannot be saved: an
    /// image pasted into a prompt fails at the commit, not at the provider. The
    /// error names the variant — "cannot serialize tagged newtype variant" —
    /// because an internally tagged enum cannot hold a value that is not a map,
    /// and every one of these four is a string or the bytes themselves.
    #[test]
    fn every_media_source_survives_a_json_round_trip() {
        let mime = MimeType::new("image/png").expect("mime");
        let sources = [
            MediaSource::Inline(b"\x89PNG\r\n\x1a\n".to_vec()),
            MediaSource::Blob(BlobId::of(b"bytes")),
            MediaSource::Url("https://example.test/a.png".to_owned()),
            MediaSource::ProviderFile(MediaFile {
                reference: ProviderFileRef::new(
                    ProviderId::new("openai").expect("provider"),
                    "file-1",
                ),
                expires_at: None,
                blob: Some(BlobId::of(b"bytes")),
            }),
        ];
        for source in sources {
            let part = MediaPart::new(MediaKind::Image, source.clone(), mime.clone());
            let json = serde_json::to_string(&part)
                .unwrap_or_else(|error| panic!("{source:?} did not serialize: {error}"));
            let back: MediaPart = serde_json::from_str(&json)
                .unwrap_or_else(|error| panic!("{source:?} did not read back: {error}"));
            assert_eq!(back, part, "{source:?} changed across the round trip");
        }
    }

    /// The same, through the `Message` the store actually writes.
    ///
    /// A media part never travels alone: it is one `Part` of an assistant or
    /// user message, and the message is what the JSON column holds. This is the
    /// shape that failed, so it is the one worth pinning.
    #[test]
    fn a_message_with_media_survives_a_json_round_trip() {
        let mime = MimeType::new("image/png").expect("mime");
        let message = Message::new(
            Role::User,
            vec![
                Part::text("what is in this picture?"),
                Part::Media(MediaPart::new(
                    MediaKind::Image,
                    MediaSource::Blob(BlobId::of(b"a png")),
                    mime,
                )),
            ],
        );
        let json = serde_json::to_string(&message).expect("a message with media serializes");
        let back: Message = serde_json::from_str(&json).expect("and reads back");
        assert_eq!(back, message);
    }
}
