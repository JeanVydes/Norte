//! The `OpenAI` embeddings surface: the `embeddings` endpoint of the profile.
//!
//! It is its own wire (`openai.embeddings`) because the body is not a chat
//! body: one `input`, an optional width and an optional encoding, and the
//! answer is a list of vectors with their indices and a usage object. Sharing
//! the chat family would leak one surface's quirks into the other.

use norte_core::{
    Embedding, EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest, EmbeddingResponse,
    EmbeddingUsage, EncodingFormat, Error, ModelId, ModelRef, Part, Result, VendorUsage,
    splice_vendor_extensions,
};
#[cfg(not(target_arch = "wasm32"))]
use norte_http::HttpClient;
#[cfg(target_arch = "wasm32")]
use norte_http::port::TransportFuture;
use norte_http::ported::read_json;
use norte_http::{Endpoint, HttpRequest, HttpTransport, Quirk, VendorProfile};
use serde_json::Value;
use std::sync::Arc;

use crate::WIRE_EMBEDDINGS;
use crate::json::opt_str;

mod types;

use types::EmbeddingsBody;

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
    /// The transport every call goes through: the native client here, or
    /// whatever a wasm host installed with
    /// [`Self::with_transport`].
    transport: Arc<dyn HttpTransport>,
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
            transport: Arc::new(HttpClient::new()?),
            #[cfg(target_arch = "wasm32")]
            transport: Arc::new(Unsupported),
        })
    }

    /// Sends through `transport` instead of the default one.
    ///
    /// This is how a wasm host reaches a provider: it implements
    /// [`HttpTransport`] (the browser's `Fetch`, a `WASI` host, its own) and
    /// passes it here. The adapter's mapping does not change.
    #[must_use]
    pub fn with_transport(mut self, transport: Arc<dyn HttpTransport>) -> Self {
        self.transport = transport;
        self
    }

    /// Reuses an existing HTTP client instead of building one.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn with_client(mut self, client: HttpClient) -> Self {
        self.transport = Arc::new(client);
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
        if request.model != self.reference {
            return Err(Error::InvalidInput(format!(
                "openai embeddings: the request is for {} but this adapter answers for {}",
                request.model, self.reference
            )));
        }
        self.capabilities.check_request(&self.reference, request)?;
        let body = EmbeddingsBody {
            model: self.reference.model.as_str().to_owned(),
            input: inputs(request)?,
            // Float is the default and is not written; anything else the
            // capabilities allowed is written in the vendor's own spelling,
            // which is the enum's serialized name.
            encoding_format: if request.encoding_format == EncodingFormat::Float {
                None
            } else {
                Some(serde_json::to_value(request.encoding_format)?)
            },
            dimensions: request.dimensions,
        };
        let mut body = serde_json::to_value(&body)?;
        let body = body
            .as_object_mut()
            .ok_or_else(|| codec("the body is not an object"))?;
        splice_vendor_extensions(&self.reference, WIRE_EMBEDDINGS, &request.extensions, body)?;
        Ok(Value::Object(body.clone()))
    }

    /// Decodes the answer to `request`, checking it is one vector per input.
    ///
    /// # Errors
    ///
    /// Returns what [`Self::decode_response`] returns, and a codec error when
    /// the answer has a different number of vectors than the request had inputs.
    pub fn response_for(
        &self,
        request: &EmbeddingRequest,
        body: &Value,
    ) -> Result<EmbeddingResponse> {
        let answer = self.decode_response(body)?;
        if answer.embeddings.len() != request.inputs.len() {
            return Err(codec(&format!(
                "the answer has {} vectors for {} inputs",
                answer.embeddings.len(),
                request.inputs.len()
            )));
        }
        Ok(answer)
    }

    /// Decodes a vendor answer into neutral vectors, in input order.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the answer is malformed, when a vector is not
    /// a whole number of finite floats, or when the indices are not one each,
    /// consecutive from zero: an answer that skips or repeats an index cannot
    /// be paired with the inputs it was asked for.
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
        // The wire does not promise order; the index does. Sorting first makes
        // the check below one pass over the positions.
        embeddings.sort_by_key(|embedding| embedding.index);
        for (position, embedding) in embeddings.iter().enumerate() {
            if usize::try_from(embedding.index).ok() != Some(position) {
                return Err(codec(
                    "the embedding indices are not unique and consecutive from zero",
                ));
            }
        }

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

    async fn embed(&self, request: EmbeddingRequest) -> Result<EmbeddingResponse> {
        let body = self.request_body(&request)?;
        let path = self
            .profile
            .endpoint_for(&self.reference, Endpoint::Embedding)?;
        // The body is a boxed `Send` stream, so the future only holds that and
        // a boxed transport call, never a runtime-specific reader: a browser
        // transport can put its `JavaScript` work on a local task and answer
        // through this channel.
        let sent = self
            .transport
            .send(HttpRequest::post_json(&self.profile, &path, &body));
        let response = sent.await?;
        let answer = read_json(response).await?;
        self.response_for(&request, &answer)
    }
}

/// A transport that has none, on a target where the default cannot exist: the
/// error says what to install instead of pretending there is a network.
#[cfg(target_arch = "wasm32")]
#[derive(Debug)]
struct Unsupported;

#[cfg(target_arch = "wasm32")]
impl HttpTransport for Unsupported {
    fn send(&self, _request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(async move {
            Err(Error::InvalidInput(
                "no transport on this target; install one with OpenAiEmbeddings::with_transport"
                    .to_owned(),
            ))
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
    Ok(Value::Array(texts.into_iter().map(Value::String).collect()))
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
/// narrowing is the point of the conversion, not an accident of it. A value
/// that does not survive the narrowing as a finite float is refused: a vector
/// with an infinity or a `NaN` in it would poison every distance computed from it.
#[allow(clippy::cast_possible_truncation)]
fn decode_vector(value: &Value) -> Result<Vec<f32>> {
    if let Some(numbers) = value.as_array() {
        return numbers
            .iter()
            .map(|number| {
                let number = number
                    .as_f64()
                    .ok_or_else(|| codec("a vector entry is not a number"))?;
                let narrowed = number as f32;
                if !number.is_finite() || !narrowed.is_finite() {
                    return Err(codec("a vector entry is not a finite float"));
                }
                Ok(narrowed)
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
    bytes
        .chunks_exact(4)
        .map(|chunk| {
            let word = <[u8; 4]>::try_from(chunk)
                .map_err(|_| codec("a base64 vector is not a whole number of floats"))?;
            let float = f32::from_le_bytes(word);
            if !float.is_finite() {
                return Err(codec(
                    "a base64 vector holds a value that is not a finite float",
                ));
            }
            Ok(float)
        })
        .collect()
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
