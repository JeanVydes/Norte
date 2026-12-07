mod request;
mod stream;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzMessages;

use norte_core::{
    Capabilities, ContinuityAdapter, Model, ModelRef, ModelRequest, ModelStream, Result,
    SupportedParam, WireFamily,
};
#[cfg(not(target_arch = "wasm32"))]
use norte_http::HttpClient;
use norte_http::{Quirk, VendorProfile};
use serde_json::Value;

use crate::WIRE_MESSAGES;
use crate::continuity::AnthropicContinuity;

/// Path appended to the vendor base `URL`.
#[cfg(not(target_arch = "wasm32"))]
const PATH: &str = "messages";

/// Path appended to the vendor base `URL` for token counting.
#[cfg(not(target_arch = "wasm32"))]
const COUNT_TOKENS_PATH: &str = "messages/count_tokens";

/// The `Anthropic` Messages API adapter.
///
/// Streaming is the only primitive: the engine always opens an `SSE` response
/// and reassembles it, so a blocking call is just a collected stream.
#[derive(Clone)]
pub struct AnthropicMessages {
    reference: ModelRef,
    capabilities: Capabilities,
    profile: VendorProfile,
    #[cfg(not(target_arch = "wasm32"))]
    client: HttpClient,
    continuity: AnthropicContinuity,
}

impl AnthropicMessages {
    /// Quirks this adapter can apply to a profile.
    pub const SUPPORTED_QUIRKS: &'static [Quirk] = &[Quirk::NoPromptCacheBreakpoints];

    /// # Errors
    ///
    /// Returns an error when the wire family name or the default `HTTP` client
    /// cannot be built.
    pub fn new(
        reference: ModelRef,
        profile: VendorProfile,
        capabilities: Capabilities,
    ) -> Result<Self> {
        profile.validate_quirks(Self::SUPPORTED_QUIRKS)?;
        let family = WireFamily::new(WIRE_MESSAGES)?;
        Ok(Self {
            continuity: AnthropicContinuity::new(family, reference.clone()),
            reference,
            capabilities,
            profile,
            #[cfg(not(target_arch = "wasm32"))]
            client: HttpClient::new()?,
        })
    }

    /// Reuses an existing HTTP client instead of building one.
    #[must_use]
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_client(mut self, client: HttpClient) -> Self {
        self.client = client;
        self
    }

    /// The vendor profile this adapter sends to.
    #[must_use]
    pub fn profile(&self) -> &VendorProfile {
        &self.profile
    }

    /// Maps an opened vendor [`norte_http::SseStream`] into neutral events.
    ///
    /// The decoding half of [`stream`](Model::stream), available on every
    /// target: a wasm host that opened the stream with its own HTTP client
    /// feeds it here, and a native host gets exactly what `stream` returns.
    pub fn decode_stream(&self, sse: norte_http::SseStream) -> ModelStream {
        stream::map(sse, self.continuity.clone())
    }

    /// The exact JSON body this adapter would `POST` for `request`.
    ///
    /// It is a pure function of the request, so a host can audit the wire — and
    /// therefore prompt-cache behaviour — without sending anything (FR-RECON-12).
    ///
    /// # Errors
    ///
    /// Returns a codec error when a part cannot be expressed on this wire.
    pub fn request_body(&self, request: &ModelRequest) -> Result<Value> {
        self.capabilities.check_request(&self.reference, request)?;
        if request.params.logprobs.is_some() {
            return Err(norte_core::Error::Capability {
                model: self.reference.clone(),
                feature: "log probabilities on the Messages wire".to_owned(),
            });
        }
        self.profile.check_wire_params(
            &self.reference,
            &request.params,
            &[
                SupportedParam::Temperature,
                SupportedParam::TopP,
                SupportedParam::TopK,
                SupportedParam::MaxOutputTokens,
                SupportedParam::StopSequences,
            ],
        )?;
        request::build_with_quirks(
            &self.reference,
            &self.continuity,
            &self.capabilities,
            request,
            self.profile.quirks(),
            true,
        )
    }

    /// Counts the tokens a request would consume, using the vendor's
    /// `messages/count_tokens` endpoint so context limits can be checked before
    /// the call.
    ///
    /// # Errors
    ///
    /// Returns an error when the request cannot be expressed on this wire or the
    /// endpoint fails.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn count_tokens(&self, request: &ModelRequest) -> Result<u64> {
        let body = request::build_with_quirks(
            &self.reference,
            &self.continuity,
            &self.capabilities,
            request,
            self.profile.quirks(),
            false,
        )?;
        let response = self
            .client
            .send_post_json(&self.profile, COUNT_TOKENS_PATH, &body)
            .await?;
        response
            .get("input_tokens")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| {
                norte_core::Error::Codec(
                    "anthropic wire: count_tokens response has no input_tokens".to_owned(),
                )
            })
    }
}

#[async_trait::async_trait]
impl Model for AnthropicMessages {
    fn reference(&self) -> &ModelRef {
        &self.reference
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn continuity(&self) -> &dyn ContinuityAdapter {
        &self.continuity
    }

    #[cfg(not(target_arch = "wasm32"))]
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream> {
        let body = self.request_body(&request)?;
        let sse = self.client.send_sse(&self.profile, PATH, &body).await?;
        Ok(self.decode_stream(sse))
    }

    #[cfg(target_arch = "wasm32")]
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream> {
        Err(norte_core::Error::Capability {
            model: self.reference.clone(),
            feature:
                "the shared HTTP transport on wasm32; use `request_body` with a host transport"
                    .to_owned(),
        })
    }
}
