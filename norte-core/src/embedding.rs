//! Embedding models: the port that turns content into vectors, and the types a
//! request and its answer are made of.
//!
//! It is deliberately not [`Model`](crate::Model): an embedding call has no
//! conversation, no stream events and no parts to fold. Its input is a batch of
//! content, its output is one vector per input plus usage, and there is nothing
//! to stream because a vector only exists when it is whole.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::capability::{Modality, ModalityCapabilities};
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct EmbeddingCapabilities {
    /// What the model accepts, with the host's limits.
    pub modalities: ModalityCapabilities,
    /// The most inputs one request may carry, where the vendor bounds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_batch: Option<u32>,
    /// The widest input the model accepts, in tokens, where known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<u64>,
    /// The width of the vector the model produces, where fixed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<u32>,
    /// Whether the request may ask for a different width.
    #[serde(default)]
    pub supports_dimensions: bool,
    /// The encoding formats the wire accepts. `Float` is always understood;
    /// anything else is offered only if it is listed here.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub encoding_formats: BTreeSet<EncodingFormat>,
}

impl EmbeddingCapabilities {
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
        if !self.supports_input(Modality::Text) {
            return Err(capability(
                "text input, which this model does not declare".to_owned(),
            ));
        }
        for part in request.inputs.iter().flatten() {
            if let Part::Media(media) = part {
                let modality = Modality::from(media.kind);
                if !self.supports_input(modality) {
                    return Err(capability(format!("input modality {modality:?}")));
                }
            }
        }
        Ok(())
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
/// It is the embedding counterpart of [`Model`](crate::Model): a contract an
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
