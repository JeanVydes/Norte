//! Content blocks and resource payloads, including the documented remainder variant for kinds this crate does not map.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The kind of a [`ContentBlock`].
///
/// The known kinds are the ones this crate maps; [`ContentKind::Other`] keeps
/// a kind a newer server added, verbatim, so nothing is lost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentKind {
    /// Text.
    Text,
    /// An image, as base64.
    Image,
    /// Audio, as base64.
    Audio,
    /// An embedded resource.
    Resource,
    /// A link to a resource.
    ResourceLink,
    /// A kind this crate does not map.
    Other(String),
}

impl ContentKind {
    /// The wire spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Resource => "resource",
            Self::ResourceLink => "resource_link",
            Self::Other(kind) => kind,
        }
    }
}

impl std::fmt::Display for ContentKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl From<&str> for ContentKind {
    fn from(kind: &str) -> Self {
        match kind {
            "text" => Self::Text,
            "image" => Self::Image,
            "audio" => Self::Audio,
            "resource" => Self::Resource,
            "resource_link" => Self::ResourceLink,
            other => Self::Other(other.to_owned()),
        }
    }
}

impl Serialize for ContentKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ContentKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let kind = String::deserialize(deserializer)?;
        Ok(Self::from(kind.as_str()))
    }
}
/// A single block of tool or prompt content.
///
/// Modelled as a lossless struct rather than a tagged enum so an unknown block
/// type from a newer server survives in [`ContentBlock::extra`] instead of
/// failing the whole response: [`ContentKind::Other`] is that documented
/// remainder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContentBlock {
    /// The block kind.
    #[serde(rename = "type")]
    pub kind: ContentKind,
    /// The text payload, for text blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The base64 payload, for image and audio blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    /// The media type, for image, audio and resource-link blocks.
    #[serde(default, rename = "mimeType", skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// The embedded resource, for resource blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceContents>,
    /// The target URI, for resource-link blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    /// The display name, for resource-link blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// An optional display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// An optional description, for resource-link blocks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Any additional fields the server sent.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl ContentBlock {
    /// Builds a text block.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self::empty(ContentKind::Text).with_text(text)
    }

    /// Builds an image block from a base64 payload.
    #[must_use]
    pub fn image(data: impl Into<String>, mime_type: impl Into<String>) -> Self {
        Self::empty(ContentKind::Image).with_data(data, mime_type)
    }

    /// Builds an audio block from a base64 payload.
    #[must_use]
    pub fn audio(data: impl Into<String>, mime_type: impl Into<String>) -> Self {
        Self::empty(ContentKind::Audio).with_data(data, mime_type)
    }

    /// Builds an embedded-resource block.
    #[must_use]
    pub fn resource(resource: ResourceContents) -> Self {
        Self {
            resource: Some(resource),
            ..Self::empty(ContentKind::Resource)
        }
    }

    /// Builds a resource-link block pointing at an external URI.
    #[must_use]
    pub fn resource_link(uri: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            uri: Some(uri.into()),
            name: Some(name.into()),
            ..Self::empty(ContentKind::ResourceLink)
        }
    }

    fn empty(kind: ContentKind) -> Self {
        Self {
            kind,
            text: None,
            data: None,
            mime_type: None,
            resource: None,
            uri: None,
            name: None,
            title: None,
            description: None,
            extra: BTreeMap::new(),
        }
    }

    fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    fn with_data(mut self, data: impl Into<String>, mime_type: impl Into<String>) -> Self {
        self.data = Some(data.into());
        self.mime_type = Some(mime_type.into());
        self
    }
}

/// A resource's contents, either inline text or a base64 blob.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResourceContents {
    /// The resource URI.
    pub uri: String,
    /// The media type, when known.
    #[serde(default, rename = "mimeType", skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    /// The inline text, for textual resources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The base64 blob, for binary resources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
    /// Any additional fields the server sent.
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

impl ResourceContents {
    /// Builds textual resource contents.
    #[must_use]
    pub fn text(uri: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            uri: uri.into(),
            mime_type: Some("text/plain".to_owned()),
            text: Some(text.into()),
            blob: None,
            extra: BTreeMap::new(),
        }
    }

    /// Builds binary resource contents from a base64 payload.
    #[must_use]
    pub fn blob(
        uri: impl Into<String>,
        mime_type: impl Into<String>,
        blob: impl Into<String>,
    ) -> Self {
        Self {
            uri: uri.into(),
            mime_type: Some(mime_type.into()),
            text: None,
            blob: Some(blob.into()),
            extra: BTreeMap::new(),
        }
    }
}
