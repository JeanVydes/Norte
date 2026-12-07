//! The `Gemini` embeddings surface: `:embedContent` and `:batchEmbedContents`.
//!
//! It shares the `google.gemini` wire family with `generateContent` on purpose:
//! the same base `URL`, the same `Content`/`Part` shapes and the same `x-api-key`
//! profile reach both, and only the method after the model name changes. The
//! body is still not a generation body, so it is built and decoded here.

use norte_core::{
    Embedding, EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse,
    EmbeddingUsage, Error, MediaPart, MediaSource, ModelRef, Part, Result, VendorUsage,
    splice_vendor_extensions,
};
#[cfg(not(target_arch = "wasm32"))]
use norte_http::HttpClient;
use norte_http::{Quirk, VendorProfile};
use serde_json::{Value, json};

use crate::WIRE_GENERATE;
use crate::json::base64_encode;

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
    #[cfg(not(target_arch = "wasm32"))]
    client: HttpClient,
}

impl GeminiEmbeddings {
    /// Quirks this adapter can apply to a profile.
    pub const SUPPORTED_QUIRKS: &'static [Quirk] = &[];

    /// # Errors
    ///
    /// Returns an error when the default `HTTP` client cannot be built.
    pub fn new(
        reference: ModelRef,
        profile: VendorProfile,
        capabilities: EmbeddingCapabilities,
    ) -> Result<Self> {
        profile.validate_quirks(Self::SUPPORTED_QUIRKS)?;
        Ok(Self {
            reference,
            capabilities,
            profile,
            #[cfg(not(target_arch = "wasm32"))]
            client: HttpClient::new()?,
        })
    }

    /// Reuses an existing HTTP client instead of building one.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn with_client(mut self, client: HttpClient) -> Self {
        self.client = client;
        self
    }

    /// The vendor profile this adapter sends to.
    #[must_use]
    pub fn profile(&self) -> &VendorProfile {
        &self.profile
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
        self.capabilities
            .check_request(&self.reference, request)?;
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
        splice_vendor_extensions(&self.reference, WIRE_GENERATE, &request.extensions, &mut body)?;
        Ok((Value::Object(body), method))
    }

    /// Decodes either answer shape into neutral vectors, in input order.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the answer carries no embeddings.
    // A JSON number is an `f64` and an embedding is an `f32` by contract, so
    // the narrowing is the point of the conversion, not an accident of it.
    #[allow(clippy::cast_possible_truncation)]
    pub fn decode_response(
        &self,
        body: &Value,
        method: Method,
    ) -> Result<EmbeddingResponse> {
        let values: Vec<&Value> = match method {
            Method::Single => body
                .get("embedding")
                .into_iter()
                .collect(),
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
                        values.iter().filter_map(Value::as_f64).map(|value| value as f32).collect()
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

    #[cfg(not(target_arch = "wasm32"))]
    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse> {
        let (body, method) = self.request_body(&request)?;
        let name = self.reference.model.as_str();
        let name = name.strip_prefix("models/").unwrap_or(name);
        let path = match method {
            Method::Single => format!("models/{name}:embedContent"),
            Method::Batch => format!("models/{name}:batchEmbedContents"),
        };
        let answer = self.client.send_post_json(&self.profile, &path, &body).await?;
        self.decode_response(&answer, method)
    }

    #[cfg(target_arch = "wasm32")]
    async fn embed(&self, _request: EmbeddingRequest) -> Result<EmbeddingResponse> {
        Err(Error::Capability {
            model: self.reference.clone(),
            feature: "the shared HTTP transport on wasm32; use `request_body` with a host transport"
                .to_owned(),
        })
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
                "data": base64_encode(bytes),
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
mod tests {
    use norte_core::{EncodingFormat, Modality, ModalityLimits, MimeType, TextPart};

    use super::*;
    use crate::WIRE_GENERATE;

    fn model() -> ModelRef {
        ModelRef::new(
            norte_core::ProviderId::new("google").expect("provider"),
            norte_core::ModelId::new("gemini-embedding-001").expect("model"),
        )
    }

    fn profile() -> VendorProfile {
        VendorProfile::new(
            norte_core::ProviderId::new("google").expect("provider"),
            norte_core::WireFamily::new(WIRE_GENERATE).expect("wire"),
            "https://generativelanguage.googleapis.com/v1beta",
        )
        .expect("profile")
    }

    fn capabilities() -> EmbeddingCapabilities {
        let mut capabilities = EmbeddingCapabilities::default();
        capabilities.supports_dimensions = true;
        capabilities.modalities.allow_input(Modality::Text, ModalityLimits::default());
        capabilities
            .modalities
            .allow_input(Modality::Image, ModalityLimits::default());
        capabilities
    }

    fn adapter() -> GeminiEmbeddings {
        GeminiEmbeddings::new(model(), profile(), capabilities()).expect("adapter")
    }

    fn request(texts: &[&str]) -> EmbeddingRequest {
        EmbeddingRequest::new(
            model(),
            texts
                .iter()
                .map(|text| vec![Part::Text(TextPart::new(*text))])
                .collect(),
        )
    }

    #[test]
    fn one_input_is_the_single_method_and_several_are_the_batch() {
        let (body, method) = adapter().request_body(&request(&["hello"])).expect("body");
        assert_eq!(method, Method::Single);
        assert_eq!(body["model"], "models/gemini-embedding-001");
        assert_eq!(body["content"]["parts"][0]["text"], "hello");

        let (body, method) = adapter().request_body(&request(&["a", "b"])).expect("body");
        assert_eq!(method, Method::Batch);
        assert_eq!(body["requests"].as_array().map(Vec::len), Some(2));
        assert_eq!(body["requests"][1]["content"]["parts"][0]["text"], "b");
        assert_eq!(body["requests"][0]["model"], "models/gemini-embedding-001");
    }

    #[test]
    fn a_requested_width_is_written_per_entry() {
        let (body, _) = adapter()
            .request_body(&request(&["a", "b"]).with_dimensions(768))
            .expect("body");
        assert_eq!(body["requests"][0]["outputDimensionality"], 768);
        assert_eq!(body["requests"][1]["outputDimensionality"], 768);
    }

    #[test]
    fn base64_is_refused_because_this_wire_has_no_encoding_format() {
        let error = adapter()
            .request_body(&request(&["x"]).with_encoding_format(EncodingFormat::Base64))
            .expect_err("no base64 on this wire");
        assert!(matches!(error, Error::Capability { .. }), "{error}");
    }

    #[test]
    fn inline_media_is_sent_as_inline_data() {
        let media = Part::Media(MediaPart::new(
            norte_core::MediaKind::Image,
            MediaSource::Inline(vec![1, 2, 3]),
            MimeType::new("image/png").expect("mime"),
        ));
        let (body, _) = adapter()
            .request_body(&EmbeddingRequest::new(model(), vec![vec![media]]))
            .expect("body");
        assert_eq!(body["content"]["parts"][0]["inlineData"]["mimeType"], "image/png");
        assert_eq!(body["content"]["parts"][0]["inlineData"]["data"], "AQID");
    }

    #[test]
    fn a_stored_blob_is_refused_until_a_media_adapter_resolves_it() {
        let media = Part::Media(MediaPart::new(
            norte_core::MediaKind::Image,
            MediaSource::Blob(norte_core::BlobId::of(b"x")),
            MimeType::new("image/png").expect("mime"),
        ));
        let error = adapter()
            .request_body(&EmbeddingRequest::new(model(), vec![vec![media]]))
            .expect_err("unresolved");
        assert!(matches!(error, Error::InvalidInput(_)), "{error}");
    }

    #[test]
    fn both_answer_shapes_decode_to_neutral_vectors() {
        let single = json!({
            "embedding": { "values": [0.5, -0.25] },
            "usageMetadata": { "promptTokenCount": 4, "totalTokenCount": 4 }
        });
        let answer = adapter().decode_response(&single, Method::Single).expect("decode");
        assert_eq!(answer.embeddings[0].index, 0);
        assert_eq!(answer.embeddings[0].vector, vec![0.5, -0.25]);
        assert_eq!(answer.usage.input_tokens, Some(4));
        assert_eq!(answer.usage.vendor.get("totalTokenCount"), Some(&json!(4)));

        let batch = json!({ "embeddings": [{ "values": [1.0] }, { "values": [2.0] }] });
        let answer = adapter().decode_response(&batch, Method::Batch).expect("decode");
        let indices: Vec<u32> = answer.embeddings.iter().map(|entry| entry.index).collect();
        assert_eq!(indices, vec![0, 1]);
    }

    #[test]
    fn an_empty_answer_is_a_codec_error() {
        let error = adapter()
            .decode_response(&json!({}), Method::Batch)
            .expect_err("empty");
        assert!(matches!(error, Error::Codec(_)), "{error}");
    }
}
