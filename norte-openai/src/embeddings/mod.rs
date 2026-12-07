//! The `OpenAI` embeddings surface: `POST /embeddings`.
//!
//! It is its own wire (`openai.embeddings`) because the body is not a chat
//! body: one `input`, an optional width and an optional encoding, and the
//! answer is a list of vectors with their indices and a usage object. Sharing
//! the chat family would leak one surface's quirks into the other.

use norte_core::{
    Embedding, EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse,
    EmbeddingUsage, Error, ModelId, ModelRef, Part, Result, VendorUsage,
    splice_vendor_extensions,
};
#[cfg(not(target_arch = "wasm32"))]
use norte_http::HttpClient;
use norte_http::{Quirk, VendorProfile};
use serde_json::{Value, json};

use crate::WIRE_EMBEDDINGS;
use crate::json::opt_str;

/// Path appended to the vendor base `URL`.
#[cfg(not(target_arch = "wasm32"))]
const PATH: &str = "embeddings";

/// The `OpenAI` embeddings adapter.
///
/// The vectors are decoded to floats whatever the wire encoded them as, and
/// ordered by the index the vendor reports, so a caller can pair the answer
/// with its inputs by position.
#[derive(Clone)]
pub struct OpenAiEmbeddings {
    reference: ModelRef,
    capabilities: EmbeddingCapabilities,
    profile: VendorProfile,
    #[cfg(not(target_arch = "wasm32"))]
    client: HttpClient,
}

impl OpenAiEmbeddings {
    /// Quirks this adapter can apply to a profile.
    pub const SUPPORTED_QUIRKS: &'static [Quirk] = &[];

    /// # Errors
    ///
    /// Returns an error when the wire family name or the default `HTTP` client
    /// cannot be built.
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

    /// The exact JSON body this adapter would `POST` for `request`.
    ///
    /// It is a pure function of the request, so a host can audit the wire
    /// without sending anything.
    ///
    /// # Errors
    ///
    /// Returns a capability error when the model does not declare what the
    /// request asks for, or an input error when a part cannot be expressed on
    /// this wire (media, which `OpenAI` embeddings take as text only).
    pub fn request_body(&self, request: &EmbeddingRequest) -> Result<Value> {
        self.capabilities
            .check_request(&self.reference, request)?;
        let inputs = inputs(request)?;
        let mut body = serde_json::Map::new();
        body.insert(
            "model".to_owned(),
            Value::String(self.reference.model.as_str().to_owned()),
        );
        body.insert("input".to_owned(), inputs);
        // Float is the default and is not written; anything else the
        // capabilities allowed is the vendor's own spelling of it.
        if request.encoding_format != norte_core::EncodingFormat::Float {
            body.insert("encoding_format".to_owned(), json!("base64"));
        }
        if let Some(dimensions) = request.dimensions {
            body.insert("dimensions".to_owned(), json!(dimensions));
        }
        splice_vendor_extensions(
            &self.reference,
            WIRE_EMBEDDINGS,
            &request.extensions,
            &mut body,
        )?;
        Ok(Value::Object(body))
    }

    /// Decodes a vendor answer into neutral vectors, in input order.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the answer is malformed or a base64 vector is
    /// not a whole number of floats.
    pub fn decode_response(&self, body: &Value) -> Result<EmbeddingResponse> {
        let entries = body
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| codec("the response carries no data array"))?;
        let mut embeddings = Vec::with_capacity(entries.len());
        for entry in entries {
            let index = entry
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|index| u32::try_from(index).ok())
                .ok_or_else(|| codec("an embedding has no index"))?;
            let vector = decode_vector(
                entry
                    .get("embedding")
                    .ok_or_else(|| codec("an embedding has no vector"))?,
            )?;
            embeddings.push(Embedding { index, vector });
        }
        // The wire does not promise order; the index does.
        embeddings.sort_by_key(|embedding| embedding.index);

        let model = opt_str(body, "model")
            .and_then(|name| ModelId::new(name).ok())
            .map_or_else(
                || self.reference.clone(),
                |model| ModelRef::new(self.reference.provider.clone(), model),
            );
        let usage = match body.get("usage") {
            Some(usage) => decode_usage(usage),
            None => EmbeddingUsage::default(),
        };
        Ok(EmbeddingResponse {
            model,
            embeddings,
            usage,
        })
    }
}

#[async_trait::async_trait]
impl EmbeddingModel for OpenAiEmbeddings {
    fn reference(&self) -> &ModelRef {
        &self.reference
    }

    fn capabilities(&self) -> &EmbeddingCapabilities {
        &self.capabilities
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse> {
        let body = self.request_body(&request)?;
        let answer = self.client.send_post_json(&self.profile, PATH, &body).await?;
        self.decode_response(&answer)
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

/// The `input` field: one string when there is one text input, an array of
/// strings otherwise, which is the shape the API documents.
///
/// # Errors
///
/// Returns an input error for any part that is not text, since this wire takes
/// text only.
fn inputs(request: &EmbeddingRequest) -> Result<Value> {
    let mut texts = Vec::with_capacity(request.inputs.len());
    for input in &request.inputs {
        let mut text = String::new();
        for part in input {
            match part {
                Part::Text(part) => text.push_str(&part.text),
                Part::Refusal(part) => text.push_str(&part.text),
                other => {
                    return Err(Error::InvalidInput(format!(
                        "openai embeddings take text only, not {}",
                        kind(other)
                    )));
                }
            }
        }
        if text.is_empty() {
            return Err(Error::InvalidInput(
                "openai embeddings refuse an empty input".to_owned(),
            ));
        }
        texts.push(text);
    }
    if texts.is_empty() {
        return Err(Error::InvalidInput(
            "openai embeddings need at least one input".to_owned(),
        ));
    }
    if texts.len() == 1 {
        return Ok(Value::String(texts.remove(0)));
    }
    Ok(Value::Array(
        texts.into_iter().map(Value::String).collect(),
    ))
}

fn kind(part: &Part) -> &'static str {
    match part {
        Part::Media(_) => "media",
        Part::ToolCall(_) => "a tool call",
        Part::ToolResult(_) => "a tool result",
        Part::Reasoning(_) => "reasoning",
        _ => "that part",
    }
}

/// One vector, as floats: a JSON array, or the base64 the wire may send.
///
/// A JSON number is an `f64` and an embedding is an `f32` by contract, so the
/// narrowing is the point of the conversion, not an accident of it.
#[allow(clippy::cast_possible_truncation)]
fn decode_vector(value: &Value) -> Result<Vec<f32>> {
    if let Some(numbers) = value.as_array() {
        return numbers
            .iter()
            .map(|number| {
                number
                    .as_f64()
                    .map(|number| number as f32)
                    .ok_or_else(|| codec("a vector entry is not a number"))
            })
            .collect();
    }
    let encoded = value
        .as_str()
        .ok_or_else(|| codec("a vector is neither an array nor a base64 string"))?;
    let bytes = crate::json::base64_decode(encoded)?;
    if bytes.len() % 4 != 0 {
        return Err(codec("a base64 vector is not a whole number of floats"));
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect())
}

fn decode_usage(value: &Value) -> EmbeddingUsage {
    let mut vendor = VendorUsage::new(value);
    let input_tokens = vendor.take(&["prompt_tokens"]);
    let mut usage = EmbeddingUsage::default();
    usage.input_tokens = input_tokens;
    usage.vendor = vendor.remainder();
    usage
}

fn codec(message: &str) -> Error {
    Error::Codec(format!("openai embeddings: {message}"))
}

#[cfg(test)]
mod tests {
    use norte_core::{EncodingFormat, MediaKind, MediaPart, MediaSource, MimeType, Part, TextPart};

    use super::*;
    use crate::WIRE_EMBEDDINGS;

    fn model() -> ModelRef {
        ModelRef::new(
            norte_core::ProviderId::new("openai").expect("provider"),
            ModelId::new("text-embedding-3-small").expect("model"),
        )
    }

    fn profile() -> VendorProfile {
        VendorProfile::new(
            norte_core::ProviderId::new("openai").expect("provider"),
            norte_core::WireFamily::new(WIRE_EMBEDDINGS).expect("wire"),
            "https://api.openai.com/v1",
        )
        .expect("profile")
    }

    fn capabilities() -> EmbeddingCapabilities {
        let mut capabilities = EmbeddingCapabilities::default();
        capabilities.supports_dimensions = true;
        capabilities.max_batch = Some(4);
        capabilities.modalities.allow_input(
            norte_core::Modality::Text,
            norte_core::ModalityLimits::default(),
        );
        capabilities
            .encoding_formats
            .insert(EncodingFormat::Base64);
        capabilities
    }

    fn adapter() -> OpenAiEmbeddings {
        OpenAiEmbeddings::new(model(), profile(), capabilities()).expect("adapter")
    }

    fn text_request(texts: &[&str]) -> EmbeddingRequest {
        EmbeddingRequest::new(
            model(),
            texts
                .iter()
                .map(|text| vec![Part::Text(TextPart::new(*text))])
                .collect(),
        )
    }

    #[test]
    fn one_input_is_a_string_and_several_are_an_array() {
        let body = adapter().request_body(&text_request(&["hello"])).expect("body");
        assert_eq!(body["input"], json!("hello"));
        assert_eq!(body["model"], "text-embedding-3-small");
        assert!(
            body.get("encoding_format").is_none(),
            "float is the default and is not written"
        );

        let body = adapter()
            .request_body(&text_request(&["a", "b"]))
            .expect("body");
        assert_eq!(body["input"], json!(["a", "b"]));
    }

    #[test]
    fn encoding_and_dimensions_are_written_when_asked() {
        let request = text_request(&["x"])
            .with_dimensions(256)
            .with_encoding_format(EncodingFormat::Base64);
        let body = adapter().request_body(&request).expect("body");
        assert_eq!(body["dimensions"], 256);
        assert_eq!(body["encoding_format"], "base64");
    }

    #[test]
    fn a_capability_the_model_does_not_declare_is_a_typed_error() {
        let mut narrow = capabilities();
        narrow.supports_dimensions = false;
        narrow.encoding_formats.clear();
        let adapter = OpenAiEmbeddings::new(model(), profile(), narrow).expect("adapter");
        let error = adapter
            .request_body(&text_request(&["x"]).with_dimensions(10))
            .expect_err("dimensions");
        assert!(matches!(error, Error::Capability { .. }));
        let error = adapter
            .request_body(&text_request(&["x"]).with_encoding_format(EncodingFormat::Base64))
            .expect_err("base64");
        assert!(matches!(error, Error::Capability { .. }));
    }

    #[test]
    fn media_is_refused_because_this_wire_is_text_only() {
        let media = Part::Media(MediaPart::new(
            MediaKind::Image,
            MediaSource::Inline(vec![1, 2, 3]),
            MimeType::new("image/png").expect("mime"),
        ));
        let request = EmbeddingRequest::new(model(), vec![vec![media]]);
        // The capability check runs first: a model that does not declare
        // image input refuses it before the wire does.
        let error = adapter().request_body(&request).expect_err("text only");
        assert!(matches!(error, Error::Capability { .. }), "{error}");

        // And one that declares images still cannot put them on this wire.
        let mut wide = capabilities();
        wide.modalities.allow_input(
            norte_core::Modality::Image,
            norte_core::ModalityLimits::default(),
        );
        let adapter = OpenAiEmbeddings::new(model(), profile(), wide).expect("adapter");
        let error = adapter.request_body(&request).expect_err("text only");
        assert!(matches!(error, Error::InvalidInput(_)), "{error}");
    }

    #[test]
    fn an_empty_input_is_refused() {
        let request = EmbeddingRequest::new(model(), vec![Vec::new()]);
        let error = adapter().request_body(&request).expect_err("empty");
        assert!(matches!(error, Error::InvalidInput(_)));
    }

    #[test]
    fn vendor_extras_are_spliced_into_the_body() {
        let mut request = text_request(&["x"]);
        request.extensions.insert(
            "openai.embeddings:user".parse().expect("extension key"),
            json!("tenant-1"),
        );
        let body = adapter().request_body(&request).expect("body");
        assert_eq!(body["user"], "tenant-1");
    }

    #[test]
    fn floats_are_decoded_in_input_order() {
        // The wire answers the second input first.
        let body = json!({
            "object": "list",
            "model": "text-embedding-3-small-2024",
            "data": [
                { "object": "embedding", "index": 1, "embedding": [3.0, 4.0] },
                { "object": "embedding", "index": 0, "embedding": [1.0, 2.0] }
            ],
            "usage": { "prompt_tokens": 5, "total_tokens": 5 }
        });
        let answer = adapter().decode_response(&body).expect("decode");
        assert_eq!(answer.embeddings[0].index, 0);
        assert_eq!(answer.embeddings[0].vector, vec![1.0, 2.0]);
        assert_eq!(answer.embeddings[1].index, 1);
        assert_eq!(answer.get(1).expect("second").vector, vec![3.0, 4.0]);
        assert_eq!(answer.usage.input_tokens, Some(5));
        assert_eq!(
            answer.usage.vendor.get("total_tokens"),
            Some(&json!(5)),
            "what the neutral field does not name survives"
        );
        assert_eq!(answer.model.model.as_str(), "text-embedding-3-small-2024");
        assert_eq!(answer.model.provider.as_str(), "openai");
    }

    #[test]
    fn a_base64_vector_is_decoded_to_floats() {
        let floats: Vec<f32> = vec![1.5, -2.25];
        let bytes: Vec<u8> = floats.iter().flat_map(|value| value.to_le_bytes()).collect();
        let encoded = crate::json::base64_encode(&bytes);
        let body = json!({
            "data": [{ "index": 0, "embedding": encoded }],
        });
        let answer = adapter().decode_response(&body).expect("decode");
        assert_eq!(answer.embeddings[0].vector, floats);
        assert_eq!(answer.usage.input_tokens, None);
    }

    #[test]
    fn a_malformed_answer_is_a_codec_error() {
        for body in [
            json!({}),
            json!({ "data": [{ "embedding": [1.0] }] }),
            json!({ "data": [{ "index": 0 }] }),
            json!({ "data": [{ "index": 0, "embedding": "not base64!" }] }),
        ] {
            let error = adapter().decode_response(&body).expect_err("malformed");
            assert!(matches!(error, Error::Codec(_)), "{error}");
        }
    }
}
