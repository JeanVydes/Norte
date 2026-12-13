//! Host-declared embedding limits and their request validation.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::request::{EmbeddingRequest, EncodingFormat};
use crate::capability::{Modality, ModalityCapabilities};
use crate::domain::part::Part;
use crate::error::Result;
use crate::id::ModelRef;

mod builder;
pub use builder::EmbeddingCapabilitiesBuilder;

/// What an embedding model declares it can do, in the same neutral vocabulary
/// generation uses.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(deny_unknown_fields))]
#[non_exhaustive]
pub struct EmbeddingCapabilities {
    /// What the model accepts, with the host's limits.
    modalities: ModalityCapabilities,
    /// The most inputs one request may carry, where the vendor bounds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    max_batch: Option<u32>,
    /// Known maximum input tokens. This is descriptive; local enforcement
    /// requires an authorized tokenizer or a provider-native count operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    max_input_tokens: Option<u64>,
    /// The width of the vector the model produces, where fixed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(range(min = 1)))]
    dimensions: Option<u32>,
    /// Whether the request may ask for a different width.
    #[serde(default)]
    supports_dimensions: bool,
    /// The encoding formats the wire accepts. `Float` is always understood;
    /// anything else is offered only if it is listed here.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    encoding_formats: BTreeSet<EncodingFormat>,
}

impl EmbeddingCapabilities {
    /// Starts the validated embedding capability builder.
    #[must_use]
    pub fn builder() -> EmbeddingCapabilitiesBuilder {
        EmbeddingCapabilitiesBuilder::default()
    }

    /// Declared input modalities and their host supplied limits.
    #[must_use]
    pub fn modalities(&self) -> &ModalityCapabilities {
        &self.modalities
    }

    /// Maximum inputs accepted in one request, when known.
    #[must_use]
    pub fn max_batch(&self) -> Option<u32> {
        self.max_batch
    }

    /// Maximum input length in tokens, when known.
    #[must_use]
    pub fn max_input_tokens(&self) -> Option<u64> {
        self.max_input_tokens
    }

    /// Fixed output width, when known.
    #[must_use]
    pub fn dimensions(&self) -> Option<u32> {
        self.dimensions
    }

    /// Whether a request may select a non-default output width.
    #[must_use]
    pub fn supports_dimensions(&self) -> bool {
        self.supports_dimensions
    }

    /// Extra non-default encodings accepted by this model and wire.
    #[must_use]
    pub fn encoding_formats(&self) -> &BTreeSet<EncodingFormat> {
        &self.encoding_formats
    }

    /// Whether the model accepts `modality` on input.
    #[must_use]
    pub fn supports_input(&self, modality: Modality) -> bool {
        self.modalities.supports_input(modality)
    }

    /// Whether the wire accepts `encoding_format`.
    #[must_use]
    pub fn supports_encoding(&self, encoding_format: EncodingFormat) -> bool {
        encoding_format == EncodingFormat::Float || self.encoding_formats.contains(&encoding_format)
    }

    /// Checks a request against what the model declares before it is sent.
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::Capability`] for a media modality the model does
    /// not accept, a batch over the limit, a width it cannot produce, or an
    /// encoding format the wire does not accept.
    pub fn check_request(&self, model: &ModelRef, request: &EmbeddingRequest) -> Result<()> {
        let capability = |feature: String| crate::Error::Capability {
            model: model.clone(),
            feature,
        };
        if request.inputs.is_empty() {
            return Err(crate::Error::InvalidInput(
                "at least one embedding input is required".into(),
            ));
        }
        if let Some(max) = self.max_batch {
            let count = u32::try_from(request.inputs.len()).unwrap_or(u32::MAX);
            if count > max {
                return Err(capability(format!(
                    "{count} embedding inputs in one request (the model takes {max})"
                )));
            }
        }
        if request.dimensions.is_some_and(|width| width == 0) {
            return Err(capability("a width of zero".to_owned()));
        }
        if request.dimensions.is_some() && !self.supports_dimensions {
            return Err(capability("a requested embedding width".to_owned()));
        }
        if !self.supports_encoding(request.encoding_format) {
            return Err(capability(format!(
                "encoding format {:?}",
                request.encoding_format
            )));
        }
        let mut counts = BTreeMap::<Modality, u32>::new();
        for input in &request.inputs {
            if input.is_empty() {
                return Err(crate::Error::InvalidInput(
                    "embedding inputs must contain at least one part".into(),
                ));
            }
            for part in input {
                let modality = match part {
                    Part::Text(_) => Modality::Text,
                    Part::Media(media) => Modality::from(media.kind),
                    _ => {
                        return Err(crate::Error::InvalidInput(
                            "embedding inputs may contain only text and media parts".into(),
                        ));
                    }
                };
                let Some(limits) = self.modalities.limits(modality) else {
                    return Err(capability(format!("input modality {modality:?}")));
                };
                if let Part::Media(media) = part {
                    if !limits.accepts_mime(&media.mime) {
                        return Err(capability(format!("MIME type {}", media.mime)));
                    }
                    if limits
                        .max_bytes()
                        .is_some_and(|max| media.inline_len() as u64 > max)
                    {
                        return Err(capability(format!(
                            "{modality:?} input exceeds its byte limit"
                        )));
                    }
                }
                let count = counts.entry(modality).or_default();
                *count = count.saturating_add(1);
                if limits.max_count().is_some_and(|max| *count > max) {
                    return Err(capability(format!("too many {modality:?} input parts")));
                }
            }
        }
        Ok(())
    }

    fn validate(&self) -> std::result::Result<(), &'static str> {
        if self.max_batch == Some(0) {
            return Err("max_batch must be greater than zero");
        }
        if self.max_input_tokens == Some(0) {
            return Err("max_input_tokens must be greater than zero");
        }
        if self.dimensions == Some(0) {
            return Err("dimensions must be greater than zero");
        }
        if self.encoding_formats.contains(&EncodingFormat::Float) {
            return Err("float is the implicit embedding encoding and must not be repeated");
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for EmbeddingCapabilities {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Descriptor {
            #[serde(default)]
            modalities: ModalityCapabilities,
            #[serde(default)]
            max_batch: Option<u32>,
            #[serde(default)]
            max_input_tokens: Option<u64>,
            #[serde(default)]
            dimensions: Option<u32>,
            #[serde(default)]
            supports_dimensions: bool,
            #[serde(default)]
            encoding_formats: BTreeSet<EncodingFormat>,
        }
        let value = Descriptor::deserialize(deserializer)?;
        let capabilities = Self {
            modalities: value.modalities,
            max_batch: value.max_batch,
            max_input_tokens: value.max_input_tokens,
            dimensions: value.dimensions,
            supports_dimensions: value.supports_dimensions,
            encoding_formats: value.encoding_formats,
        };
        capabilities.validate().map_err(serde::de::Error::custom)?;
        Ok(capabilities)
    }
}
