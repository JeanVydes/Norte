//! Embedding models: the port that turns content into vectors, and the types a
//! request and its answer are made of.
//!
//! It is deliberately not [`crate::Model`]: an embedding call has no
//! conversation, no stream events and no parts to fold. Its input is a batch of
//! content, its output is one vector per input plus usage, and there is nothing
//! to stream because a vector only exists when it is whole.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capability::{Modality, ModalityCapabilities, ModalityCapabilitiesBuilder};
use crate::domain::part::Part;
use crate::error::Result;
use crate::id::{ModelRef, VendorExtensionKey};

/// What one input is: the content to embed.
///
/// The same [`Part`] vocabulary generation uses, so a text input is a text
/// part and a picture is a media part the [`MediaAdapter`] resolves before the
/// body is built. A vendor that only takes text refuses the media with a typed
/// error rather than dropping it.
///
/// [`MediaAdapter`]: crate::MediaAdapter
pub type EmbeddingInput = Vec<Part>;

/// How the vendor returns a vector.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EncodingFormat {
    /// A JSON array of numbers, the default everywhere.
    #[default]
    Float,
    /// A base64 string of packed floats, which `OpenAI` accepts to save bytes.
    Base64,
}

/// Everything an embedding request carries.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmbeddingRequest {
    /// The exact model that must answer.
    pub model: ModelRef,
    /// One entry per vector wanted, in the order the caller wants them back.
    pub inputs: Vec<EmbeddingInput>,
    /// The width to truncate the vectors to, where the model takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<u32>,
    /// How the vendor should encode the vector on the wire.
    pub encoding_format: EncodingFormat,
    /// Vendor request extras, keyed `<wire-family>:<field>`, spliced the same
    /// way a generation request's are.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<VendorExtensionKey, Value>,
}

impl EmbeddingRequest {
    /// Creates one text input per string, with the same request contract used
    /// for mixed text and media inputs.
    #[must_use]
    pub fn text<I, S>(model: ModelRef, inputs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::new(
            model,
            inputs
                .into_iter()
                .map(|text| vec![Part::text(text)])
                .collect(),
        )
    }

    /// A request for `model` embedding `inputs`, everything else at its default.
    #[must_use]
    pub fn new(model: ModelRef, inputs: Vec<EmbeddingInput>) -> Self {
        Self {
            model,
            inputs,
            dimensions: None,
            encoding_format: EncodingFormat::default(),
            extensions: BTreeMap::new(),
        }
    }

    /// Truncates the vectors to `dimensions`, where the model takes a width.
    #[must_use]
    pub fn with_dimensions(mut self, dimensions: u32) -> Self {
        self.dimensions = Some(dimensions);
        self
    }

    /// Asks for `encoding_format` on the wire.
    #[must_use]
    pub fn with_encoding_format(mut self, encoding_format: EncodingFormat) -> Self {
        self.encoding_format = encoding_format;
        self
    }
}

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

/// Builder for a validated embedding capability descriptor.
#[derive(Clone, Debug, Default)]
pub struct EmbeddingCapabilitiesBuilder {
    capabilities: EmbeddingCapabilities,
    modalities: ModalityCapabilitiesBuilder,
}

impl EmbeddingCapabilitiesBuilder {
    /// Declares one input modality without extra restrictions.
    #[must_use]
    pub fn input(mut self, modality: Modality) -> Self {
        self.modalities = self.modalities.input(modality);
        self
    }

    /// Declares one input modality with host-defined limits.
    #[must_use]
    pub fn input_limits(mut self, modality: Modality, limits: crate::ModalityLimits) -> Self {
        self.modalities = self.modalities.input_limits(modality, limits);
        self
    }

    /// Sets the fixed output width, where known.
    #[must_use]
    pub fn dimensions(mut self, dimensions: u32) -> Self {
        self.capabilities.dimensions = Some(dimensions);
        self
    }

    /// Declares that request-specific output widths are accepted.
    #[must_use]
    pub fn supports_dimensions(mut self, supported: bool) -> Self {
        self.capabilities.supports_dimensions = supported;
        self
    }

    /// Sets the maximum number of inputs in one request.
    #[must_use]
    pub fn max_batch(mut self, maximum: u32) -> Self {
        self.capabilities.max_batch = Some(maximum);
        self
    }

    /// Sets the maximum input token length, where known.
    #[must_use]
    pub fn max_input_tokens(mut self, maximum: u64) -> Self {
        self.capabilities.max_input_tokens = Some(maximum);
        self
    }

    /// Adds one non-default encoding accepted by the wire.
    #[must_use]
    pub fn encoding_format(mut self, format: EncodingFormat) -> Self {
        if format != EncodingFormat::Float {
            self.capabilities.encoding_formats.insert(format);
        }
        self
    }

    /// Adds every supplied non-default encoding.
    #[must_use]
    pub fn encoding_formats(mut self, formats: impl IntoIterator<Item = EncodingFormat>) -> Self {
        for format in formats {
            if format != EncodingFormat::Float {
                self.capabilities.encoding_formats.insert(format);
            }
        }
        self
    }

    /// Validates and builds the descriptor.
    ///
    /// # Errors
    ///
    /// Returns an error for zero limits, inconsistent modality constraints, or
    /// an explicit declaration of the implicit `float` encoding.
    pub fn build(mut self) -> Result<EmbeddingCapabilities> {
        self.capabilities.modalities = self.modalities.build();
        self.capabilities
            .validate()
            .map_err(|error| crate::Error::InvalidInput(error.into()))?;
        Ok(self.capabilities)
    }
}

/// One vector, and which input it is the answer for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Embedding {
    /// The position of the input this vector belongs to.
    pub index: u32,
    /// The vector itself, always floats however the wire encoded it.
    pub vector: Vec<f32>,
}

/// The tokens an embedding call was billed for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EmbeddingUsage {
    /// Prompt tokens, as the vendor counted them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    /// Whatever the vendor reported and this vocabulary does not model, kept
    /// verbatim under its own key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vendor: BTreeMap<String, Value>,
}

/// What an embedding call answered with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmbeddingResponse {
    /// The model that answered, which may be a resolved alias.
    pub model: ModelRef,
    /// One vector per input, ordered by [`Embedding::index`].
    pub embeddings: Vec<Embedding>,
    /// What the call was billed for.
    pub usage: EmbeddingUsage,
}

impl EmbeddingResponse {
    /// The vector of the input at `index`.
    #[must_use]
    pub fn get(&self, index: u32) -> Option<&Embedding> {
        self.embeddings
            .iter()
            .find(|embedding| embedding.index == index)
    }
}

/// The port that turns content into vectors.
///
/// It is the embedding counterpart of [`crate::Model`]: a contract an
/// adapter implements and a host calls with its own data. It runs nothing by
/// itself and creates no session.
#[async_trait::async_trait]
pub trait EmbeddingModel: Send + Sync {
    /// The exact model this port answers for, as the host named it.
    fn reference(&self) -> &ModelRef;

    /// What this model declares it can do.
    fn capabilities(&self) -> &EmbeddingCapabilities;

    /// Embeds every input of `request`, one vector each.
    ///
    /// The vectors come back indexed by input position; an adapter that
    /// receives them out of order sorts them before answering.
    ///
    /// # Errors
    ///
    /// Returns a transport or wire error when the request cannot run.
    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse>;
}
