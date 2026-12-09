//! The `Gemini` embeddings surface: `:embedContent` and `:batchEmbedContents`.
//!
//! It shares the `google.gemini` wire family with `generateContent` on purpose:
//! the same base `URL`, the same `Content`/`Part` shapes and the same `x-api-key`
//! profile reach both, and only the method after the model name changes. The
//! body is still not a generation body, so it is built and decoded here.

use std::sync::Arc;

use norte_core::{
    Embedding, EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse,
    EmbeddingUsage, Error, MediaPart, MediaSource, ModelRef, ModelRequest, ModelStream, Part,
    Result, VendorUsage, splice_vendor_extensions,
};
use norte_http::{
    Endpoint, HttpRequest, HttpTransport, Quirk, Quirks, SseStream, VendorProfile, WireAdapter,
};
use serde_json::{Value, json};

use norte_core::no_continuity::NoContinuity;

use crate::WIRE_GENERATE;

/// The `Gemini` embedding adapter.
///
/// Vectors are floats, one per input, ordered by input position. The wire has no
/// encoding format, so only [`EncodingFormat::Float`](norte_core::EncodingFormat)
/// is accepted, and the width can be truncated when the model allows it.
#[derive(Clone)]
pub struct GeminiEmbeddings {
    reference: ModelRef,
    capabilities: EmbeddingCapabilities,
    profile: VendorProfile,
    /// The transport every call goes through: the target's default, or one a
    /// host installed.
    transport: Arc<dyn HttpTransport>,
}

impl GeminiEmbeddings {
    /// The exact JSON body for `request`, and whether it targets the single or
    /// the batch method: one input is `embedContent`, more is
    /// `batchEmbedContents`.
    ///
    /// # Errors
    ///
    /// Returns a capability error for what the model does not declare, and an
    /// input error for a part this wire cannot express (an unresolved blob).
    pub fn request_body(&self, request: &EmbeddingRequest) -> Result<(Value, Method)> {
        self.capabilities.check_request(&self.reference, request)?;
        let model = qualified(&self.reference);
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
            &self.reference,
            WIRE_GENERATE,
            &request.extensions,
            &mut body,
        )?;
        Ok((Value::Object(body), method))
    }

    /// Decodes either answer shape into neutral vectors, in input order.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the answer carries no embeddings.
    // A JSON number is an `f64` and an embedding is an `f32` by contract, so
    // the narrowing is the point of the conversion, not an accident of it.
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a vendor embedding value is a finite f64 that fits an f32"
    )]
    pub fn decode_response(&self, body: &Value, method: Method) -> Result<EmbeddingResponse> {
        let values: Vec<&Value> = match method {
            Method::Single => body.get("embedding").into_iter().collect(),
            Method::Batch => body
                .get("embeddings")
                .and_then(Value::as_array)
                .map(|entries| entries.iter().collect())
                .unwrap_or_default(),
        };
        if values.is_empty() {
            return Err(Error::Codec(
                "gemini embeddings: the response carries no embedding".to_owned(),
            ));
        }
        let embeddings = values
            .into_iter()
            .enumerate()
            .map(|(index, entry)| {
                let vector = entry
                    .get("values")
                    .and_then(Value::as_array)
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(Value::as_f64)
                            .map(|value| value as f32)
                            .collect()
                    })
                    .unwrap_or_default();
                Embedding {
                    index: u32::try_from(index).unwrap_or(u32::MAX),
                    vector,
                }
            })
            .collect();
        let usage = body
            .get("usageMetadata")
            .map_or_else(EmbeddingUsage::default, decode_usage);
        Ok(EmbeddingResponse {
            model: self.reference.clone(),
            embeddings,
            usage,
        })
    }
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
        &self.reference
    }

    fn capabilities(&self) -> &EmbeddingCapabilities {
        &self.capabilities
    }

    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse> {
        let (body, method) = self.request_body(&request)?;
        // The batch call has its own resource, so it is named directly; the
        // single one is the profile's embedding endpoint.
        let path = match method {
            Method::Single => self
                .profile
                .endpoint_for(&self.reference, Endpoint::Embedding)?,
            Method::Batch => {
                let name = self.reference.model.as_str();
                let name = name.strip_prefix("models/").unwrap_or(name);
                format!("models/{name}:batchEmbedContents")
            }
        };
        let sent = self
            .transport
            .send(HttpRequest::post_json(&self.profile, &path, &body)?);
        let answer = norte_http::ported::read_json(sent.await?).await?;
        self.decode_response(&answer, method)
    }
}

impl WireAdapter for GeminiEmbeddings {
    /// No quirk changes an embedding body: the wire has one method per input count and no generation settings.
    fn supports(_quirk: &Quirk) -> bool {
        false
    }
    type Capabilities = EmbeddingCapabilities;
    type WireStream = SseStream;

    fn new(
        reference: ModelRef,
        profile: VendorProfile,
        capabilities: EmbeddingCapabilities,
    ) -> Result<Self> {
        profile.validate_quirks(Self::supports)?;
        Ok(Self {
            reference,
            capabilities,
            profile,
            transport: Self::default_transport()?,
        })
    }

    fn profile(&self) -> &VendorProfile {
        &self.profile
    }

    fn transport(&self) -> &Arc<dyn HttpTransport> {
        &self.transport
    }

    fn set_transport(&mut self, transport: Arc<dyn HttpTransport>) {
        self.transport = transport;
    }

    /// The body, with `quirks` applied: this wire has none it can apply, so the
    /// argument changes nothing (a profile that declared one would have been
    /// refused by `new`).
    ///
    /// # Errors
    ///
    /// Returns an input error: an embedding call is not a generation, and this
    /// wire has no generation body.
    fn request_body_with_quirks(&self, request: &ModelRequest, _quirks: &Quirks) -> Result<Value> {
        Err(Error::InvalidInput(format!(
            "gemini embeddings: {} is a generation request, not an embedding one",
            request.model
        )))
    }

    fn continuity(&self) -> &dyn norte_core::ContinuityAdapter {
        &NoContinuity
    }

    /// Nothing: an embedding answer is one document, not a stream of events.
    fn decode_stream(&self, _sse: SseStream) -> ModelStream {
        Box::pin(norte_core::synthetic_stream(Vec::new()))
    }
}

/// The fully qualified `models/...` resource name the body requires.
fn qualified(model: &ModelRef) -> String {
    let name = model.model.as_str();
    if name.starts_with("models/") {
        name.to_owned()
    } else {
        format!("models/{name}")
    }
}

/// One input as a Gemini `Content`: text parts and inline media, the two the
/// embeddings method accepts.
fn content(parts: &[Part]) -> Result<Value> {
    let mut mapped = Vec::with_capacity(parts.len());
    for part in parts {
        match part {
            Part::Text(text) => mapped.push(json!({ "text": text.text })),
            Part::Refusal(refusal) => mapped.push(json!({ "text": refusal.text })),
            Part::Media(media) => mapped.push(media_part(media)?),
            other => {
                return Err(Error::InvalidInput(format!(
                    "gemini embeddings take text and media only, not {other:?}"
                )));
            }
        }
    }
    Ok(json!({ "parts": mapped }))
}

fn media_part(media: &MediaPart) -> Result<Value> {
    match &media.source {
        MediaSource::Inline(bytes) => Ok(json!({
            "inlineData": {
                "mimeType": media.mime.as_str(),
                "data": norte_core::wire::base64_encode(bytes),
            }
        })),
        _ => Err(Error::InvalidInput(
            "gemini: a media part is still stored as a blob; configure a MediaAdapter".to_owned(),
        )),
    }
}

fn decode_usage(value: &Value) -> EmbeddingUsage {
    let mut vendor = VendorUsage::new(value);
    let input_tokens = vendor.take(&["promptTokenCount"]);
    let mut usage = EmbeddingUsage::default();
    usage.input_tokens = input_tokens;
    usage.vendor = vendor.remainder();
    usage
}

#[cfg(test)]
#[path = "../../tests/unit/embed/tests.rs"]
mod tests;
