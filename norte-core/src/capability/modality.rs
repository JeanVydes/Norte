//! Host-declared input modalities and their constraints.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::domain::media::{MediaKind, MimeType};
use crate::error::{Error, Result};

pub use norte_types::Modality;
impl From<MediaKind> for Modality {
    fn from(kind: MediaKind) -> Self {
        match kind {
            MediaKind::Image => Modality::Image,
            MediaKind::Audio => Modality::Audio,
            MediaKind::Video => Modality::Video,
            MediaKind::Document => Modality::Document,
        }
    }
}

/// Per-modality limits supplied by the host. Every field is optional and an
/// empty set means "no restriction": the framework enforces only what the host
/// configures, so it never needs to know any model.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ModalityLimits {
    /// Accepted MIME types. Empty means any MIME type is accepted.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) mime_types: BTreeSet<MimeType>,
    /// Maximum inline payload size in bytes, when the bytes travel with the part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub(super) max_bytes: Option<u64>,
    /// Maximum number of parts of this modality per request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    pub(super) max_count: Option<u32>,
}

impl ModalityLimits {
    /// Starts a builder for host-local modality constraints.
    #[must_use]
    pub fn builder() -> ModalityLimitsBuilder {
        ModalityLimitsBuilder::default()
    }

    /// Accepted MIME types. An empty set accepts any MIME type.
    #[must_use]
    pub fn mime_types(&self) -> &BTreeSet<MimeType> {
        &self.mime_types
    }

    /// Maximum inline payload size, when configured.
    #[must_use]
    pub fn max_bytes(&self) -> Option<u64> {
        self.max_bytes
    }

    /// Maximum number of parts in one request, when configured.
    #[must_use]
    pub fn max_count(&self) -> Option<u32> {
        self.max_count
    }

    /// Whether the limits accept a MIME type; no configured types accepts any.
    #[must_use]
    pub fn accepts_mime(&self, mime: &MimeType) -> bool {
        self.mime_types.is_empty() || self.mime_types.contains(mime)
    }
}

impl<'de> Deserialize<'de> for ModalityLimits {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Repr {
            #[serde(default)]
            pub(super) mime_types: BTreeSet<MimeType>,
            #[serde(default)]
            pub(super) max_bytes: Option<u64>,
            #[serde(default)]
            pub(super) max_count: Option<u32>,
        }
        let value = Repr::deserialize(deserializer)?;
        let limits = ModalityLimits {
            mime_types: value.mime_types,
            max_bytes: value.max_bytes,
            max_count: value.max_count,
        };
        limits.validate().map_err(serde::de::Error::custom)?;
        Ok(limits)
    }
}

impl ModalityLimits {
    fn validate(&self) -> Result<()> {
        if self.max_bytes == Some(0) || self.max_count == Some(0) {
            return Err(Error::InvalidInput(
                "modality limits must be positive when specified".into(),
            ));
        }
        Ok(())
    }
}

/// Builder for [`ModalityLimits`].
#[derive(Clone, Debug, Default)]
pub struct ModalityLimitsBuilder {
    limits: ModalityLimits,
}

impl ModalityLimitsBuilder {
    /// Adds one accepted MIME type.
    #[must_use]
    pub fn mime_type(mut self, mime: MimeType) -> Self {
        self.limits.mime_types.insert(mime);
        self
    }

    /// Adds each accepted MIME type.
    #[must_use]
    pub fn mime_types(mut self, mime_types: impl IntoIterator<Item = MimeType>) -> Self {
        self.limits.mime_types.extend(mime_types);
        self
    }

    /// Sets the maximum inline byte length.
    #[must_use]
    pub fn max_bytes(mut self, bytes: u64) -> Self {
        self.limits.max_bytes = Some(bytes);
        self
    }

    /// Sets the maximum number of parts of this modality.
    #[must_use]
    pub fn max_count(mut self, count: u32) -> Self {
        self.limits.max_count = Some(count);
        self
    }

    /// Validates and finishes the limits.
    ///
    /// # Errors
    ///
    /// Returns an error when a configured byte or part limit is zero.
    pub fn build(self) -> Result<ModalityLimits> {
        self.limits.validate()?;
        Ok(self.limits)
    }
}
