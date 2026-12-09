//! The `OpenAI` embeddings surface: the `embeddings` endpoint of the profile.
//!
//! It is its own wire (`openai.embeddings`) because the body is not a chat
//! body: one `input`, an optional width and an optional encoding, and the
//! answer is a list of vectors with their indices and a usage object. Sharing
//! the chat family would leak one surface's quirks into the other.

use norte_core::{
    ContinuityAdapter, Embedding, EmbeddingCapabilities, EmbeddingModel, EmbeddingRequest,
    EmbeddingResponse, EmbeddingUsage, EncodingFormat, Error, ModelId, ModelRef, ModelStream,
    Result,
};
use norte_http::ported::read_json;
use norte_http::{
    Endpoint, HttpRequest, HttpTransport, Quirk, Quirks, SseStream, VendorProfile, WireAdapter,
};
use serde_json::Value;
use std::sync::Arc;

use crate::WIRE_EMBEDDINGS;
use norte_core::no_continuity::NoContinuity;

use super::types;

use super::answer::{codec, decode_usage, decode_vector};
use super::input::inputs;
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

impl WireAdapter for OpenAiEmbeddings {
    /// No quirk changes an embedding body: the wire has one field per input and
    /// no generation settings, so a profile that declared one is refused.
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

    /// The body, with `quirks` applied: this wire has none it can apply, so
    /// the argument changes nothing (a profile that declared one would have
    /// been refused by `new`).
    ///
    /// # Errors
    ///
    /// Returns an input error: an embedding call is not a generation, and this
    /// wire has no generation body.
    fn request_body_with_quirks(
        &self,
        request: &norte_core::ModelRequest,
        _quirks: &Quirks,
    ) -> Result<Value> {
        Err(Error::InvalidInput(format!(
            "openai embeddings: {} is a generation request, not an embedding one",
            request.model
        )))
    }

    fn continuity(&self) -> &dyn ContinuityAdapter {
        &NoContinuity
    }

    /// Nothing: an embedding answer is one document, not a stream of events.
    /// The answer is read by [`Self::decode_response`], and this port exists
    /// only because the trait describes every wire at once.
    fn decode_stream(&self, _sse: norte_http::SseStream) -> ModelStream {
        Box::pin(norte_core::synthetic_stream(Vec::new()))
    }
}

impl OpenAiEmbeddings {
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
        Ok(serde_json::to_value(self.prepare_request(request)?)?)
    }

    pub(crate) fn prepare_request(
        &self,
        request: &EmbeddingRequest,
    ) -> Result<impl serde::Serialize> {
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
                Some(request.encoding_format)
            },
            dimensions: request.dimensions,
        };
        crate::request_extensions::prepare(
            body,
            &self.reference,
            WIRE_EMBEDDINGS,
            &request.extensions,
            None,
            |_| Ok(()),
        )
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

        let model = norte_core::wire::opt_str(body, "model")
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
        let body = self.prepare_request(&request)?;
        let path = self
            .profile
            .endpoint_for(&self.reference, Endpoint::Embedding)?;
        // The body is a boxed `Send` stream, so the future only holds that and
        // a boxed transport call, never a runtime-specific reader: a browser
        // transport can put its `JavaScript` work on a local task and answer
        // through this channel.
        let sent = self
            .transport
            .send(HttpRequest::post_json(&self.profile, &path, &body)?);
        let response = norte_http::ported::check_status(sent.await?).await?;
        let answer = read_json(response).await?;
        self.response_for(&request, &answer)
    }
}
