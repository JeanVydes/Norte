//! A request and the content values an embedding wire receives.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::part::Part;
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
