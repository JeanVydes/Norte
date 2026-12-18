//! The `Gemini` embeddings surface: `:embedContent` and `:batchEmbedContents`.
//!
//! It shares the `google.gemini` wire family with `generateContent` on purpose:
//! the same base `URL`, the same `Content`/`Part` shapes and the same `x-api-key`
//! profile reach both, and only the method after the model name changes. The
//! body is still not a generation body, so it is built and decoded here.

use std::sync::Arc;

use norte_core::{
    Embedding, EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse,
    EmbeddingUsage, Error, ModelRef, Result, splice_vendor_extensions,
};
use norte_http::{Endpoint, HttpRequest, HttpTransport, ModelBinding, VendorProfile};
use serde_json::{Value, json};

use crate::WIRE_EMBEDDINGS;

mod wire;

use wire::{content, decode_usage, qualified};

/// The `Gemini` embedding adapter.
///
/// Vectors are floats, one per input, ordered by input position. The wire has no
/// encoding format, so only [`EncodingFormat::Float`](norte_core::EncodingFormat)
/// is accepted, and the width can be truncated when the model allows it.
#[derive(Clone)]
pub struct GeminiEmbeddings {
    binding: ModelBinding,
    capabilities: EmbeddingCapabilities,
}

impl GeminiEmbeddings {
    /// Builds the embeddings codec over a validated service/model binding.
    ///
    /// # Errors
    /// Rejects a foreign wire family or a profile quirk this codec cannot apply.
    pub fn new(binding: ModelBinding, capabilities: EmbeddingCapabilities) -> Result<Self> {
        if !binding.profile().wire().matches_any(&[WIRE_EMBEDDINGS]) {
            return Err(Error::InvalidInput(format!(
                "gemini embeddings requires wire {WIRE_EMBEDDINGS}, received {}",
                binding.profile().wire()
            )));
        }
        binding.profile().validate_quirks(|_| false)?;
        Ok(Self {
            binding,
            capabilities,
        })
    }

    /// The profile used by this adapter.
    #[must_use]
    pub fn profile(&self) -> &VendorProfile {
        self.binding.profile()
    }

    /// The transport shared with this adapter's service binding.
    #[must_use]
    pub fn transport(&self) -> &Arc<dyn HttpTransport> {
        self.binding.transport()
    }

    /// The exact JSON body for `request`, and whether it targets the single or
    /// the batch method: one input is `embedContent`, more is
    /// `batchEmbedContents`.
    ///
    /// # Errors
    ///
    /// Returns a capability error for what the model does not declare, and an
    /// input error for a part this wire cannot express (an unresolved blob).
    pub fn request_body(&self, request: &EmbeddingRequest) -> Result<(Value, Method)> {
        if request.model != *self.binding.reference() {
            return Err(Error::InvalidInput(format!(
                "gemini embeddings: request is for {:?} but this adapter is bound to {:?}",
                request.model,
                self.binding.reference()
            )));
        }
        self.capabilities
            .check_request(self.binding.reference(), request)?;
        if request.inputs.is_empty() {
            return Err(Error::InvalidInput(
                "gemini embeddings: at least one input is required".into(),
            ));
        }
        let model = qualified(self.binding.reference());
        let mut body = serde_json::Map::new();
        let method = if request.inputs.len() == 1 {
            body.insert("model".to_owned(), Value::String(model.clone()));
            body.insert(
                "content".to_owned(),
                content(request.inputs.first().map_or(&[][..], Vec::as_slice))?,
            );
            if let Some(dimensions) = request.dimensions {
                body.insert("outputDimensionality".to_owned(), json!(dimensions));
            }
            Method::Single
        } else {
            let requests: Vec<Value> = request
                .inputs
                .iter()
                .map(|input| {
                    let mut entry = serde_json::Map::new();
                    entry.insert("model".to_owned(), Value::String(model.clone()));
                    entry.insert("content".to_owned(), content(input)?);
                    if let Some(dimensions) = request.dimensions {
                        entry.insert("outputDimensionality".to_owned(), json!(dimensions));
                    }
                    Ok(Value::Object(entry))
                })
                .collect::<Result<_>>()?;
            body.insert("requests".to_owned(), Value::Array(requests));
            Method::Batch
        };
        splice_vendor_extensions(
            self.binding.reference(),
            WIRE_EMBEDDINGS,
            &request.extensions,
            &mut body,
        )?;
        Ok((Value::Object(body), method))
    }

    /// Decodes either answer shape and checks its cardinality against the request.
    ///
    /// # Errors
    /// Returns a codec error for missing, malformed, empty, non-finite, oversized, or
    /// incorrectly sized vectors, or a response count different from the request.
    pub fn decode_response(
        &self,
        request: &EmbeddingRequest,
        body: &Value,
        method: Method,
    ) -> Result<EmbeddingResponse> {
        if request.model != *self.binding.reference() {
            return Err(Error::InvalidInput(
                "gemini embeddings: response request uses a different model".into(),
            ));
        }
        let expected_count = request.inputs.len();
        let method_matches = match method {
            Method::Single => expected_count == 1,
            Method::Batch => expected_count > 1,
        };
        if !method_matches {
            return Err(Error::InvalidInput(
                "gemini embeddings: response method does not match request cardinality".into(),
            ));
        }
        let values: Vec<&Value> = match method {
            Method::Single => vec![body.get("embedding").ok_or_else(|| {
                Error::Codec("gemini embeddings: missing `embedding` object".into())
            })?],
            Method::Batch => body
                .get("embeddings")
                .and_then(Value::as_array)
                .map(|entries| entries.iter().collect())
                .ok_or_else(|| {
                    Error::Codec("gemini embeddings: missing `embeddings` array".into())
                })?,
        };
        if values.len() != expected_count {
            return Err(Error::Codec(format!(
                "gemini embeddings: response has {} vectors for {expected_count} inputs",
                values.len()
            )));
        }
        let expected_dimensions = request.dimensions.or(self.capabilities.dimensions());
        let embeddings = values
            .into_iter()
            .enumerate()
            .map(|(index, entry)| -> Result<Embedding> {
                let raw_values =
                    entry
                        .get("values")
                        .and_then(Value::as_array)
                        .ok_or_else(|| {
                            Error::Codec("gemini embeddings: missing `values` array".into())
                        })?;
                if raw_values.is_empty() {
                    return Err(Error::Codec("gemini embeddings: vector is empty".into()));
                }
                let vector = raw_values
                    .iter()
                    .map(f32_value)
                    .collect::<Result<Vec<_>>>()?;
                if expected_dimensions.is_some_and(|expected| {
                    vector.len() != usize::try_from(expected).unwrap_or(usize::MAX)
                }) {
                    return Err(Error::Codec(format!(
                        "gemini embeddings: vector has {} dimensions; expected {}",
                        vector.len(),
                        expected_dimensions.unwrap_or_default()
                    )));
                }
                Ok(Embedding {
                    index: u32::try_from(index).map_err(|_| Error::LimitExceeded {
                        what: "embedding result index".into(),
                        limit: usize::try_from(u32::MAX).unwrap_or(usize::MAX),
                    })?,
                    vector,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let usage = body
            .get("usageMetadata")
            .map_or_else(EmbeddingUsage::default, decode_usage);
        Ok(EmbeddingResponse {
            model: self.binding.reference().clone(),
            embeddings,
            usage,
        })
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "the range check proves the finite JSON number fits the f32 domain"
)]
fn f32_value(value: &Value) -> Result<f32> {
    let number = value
        .as_f64()
        .filter(|number| number.is_finite() && number.abs() <= f64::from(f32::MAX))
        .ok_or_else(|| {
            Error::Codec("gemini embeddings: vector contains an invalid number".into())
        })?;
    Ok(number as f32)
}

/// Which Gemini method a body targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Method {
    /// `:embedContent`, one input.
    Single,
    /// `:batchEmbedContents`, several inputs.
    Batch,
}

#[async_trait::async_trait]
impl EmbeddingModel for GeminiEmbeddings {
    fn reference(&self) -> &ModelRef {
        self.binding.reference()
    }

    fn capabilities(&self) -> &EmbeddingCapabilities {
        &self.capabilities
    }

    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse> {
        let (body, method) = self.request_body(&request)?;
        let path = match method {
            Method::Single => self
                .binding
                .profile()
                .endpoint_for(self.binding.reference(), Endpoint::Embedding)?,
            Method::Batch => self
                .binding
                .profile()
                .endpoint_for(self.binding.reference(), Endpoint::BatchEmbedding)?,
        };
        let sent = self.binding.transport().send(HttpRequest::post_json(
            self.binding.profile(),
            &path,
            &body,
        )?);
        let answer = norte_http::ported::check_status(sent.await?).await?;
        let answer = norte_http::ported::read_json(answer).await?;
        self.decode_response(&request, &answer, method)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/embed/tests.rs"]
mod tests;
