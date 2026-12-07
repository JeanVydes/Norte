mod request;
mod stream;
mod types;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzResponses;

use norte_core::{
    Capabilities, ContinuityAdapter, Model, ModelRef, ModelRequest, ModelStream, Result,
    SupportedParam, WireFamily,
};
#[cfg(not(target_arch = "wasm32"))]
use norte_http::HttpClient;
use norte_http::{Endpoint, Quirk, Quirks, VendorProfile};
use serde_json::Value;

use crate::WIRE_RESPONSES;
use crate::continuity::OpenAiContinuity;

/// The `OpenAI` Responses API adapter.
///
/// Streaming is the only primitive: the engine always opens an `SSE` response
/// and reassembles it, so a blocking call is just a collected stream.
#[derive(Clone)]
pub struct OpenAiResponses {
    reference: ModelRef,
    capabilities: Capabilities,
    profile: VendorProfile,
    #[cfg(not(target_arch = "wasm32"))]
    client: HttpClient,
    continuity: OpenAiContinuity,
}

impl OpenAiResponses {
    /// Quirks this adapter can apply to a profile.
    pub const SUPPORTED_QUIRKS: &'static [Quirk] =
        &[Quirk::NoPromptCacheKey, Quirk::NoPromptCacheBreakpoints];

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
        let family = WireFamily::new(WIRE_RESPONSES)?;
        Ok(Self {
            continuity: OpenAiContinuity::new(family, reference.clone()),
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
    /// Returns a codec error when a part cannot be expressed on this wire, or
    /// a capability error when structured output or reasoning effort (including
    /// vendor extensions) conflicts with the profile's quirks. Automatic session
    /// cache keys are omitted for `NoPromptCacheKey`; explicit cache-key
    /// extensions are rejected instead.
    pub fn request_body(&self, request: &ModelRequest) -> Result<Value> {
        self.request_body_with_quirks(request, self.profile.quirks())
    }

    /// The exact JSON body for `request`, with `quirks` applied as if the
    /// profile declared them. `request_body` is this with the profile's own.
    ///
    /// # Errors
    ///
    /// Returns a codec error when a part cannot be expressed on this wire, or a
    /// capability error when a field the quirks forbid was requested.
    pub fn request_body_with_quirks(
        &self,
        request: &ModelRequest,
        quirks: &Quirks,
    ) -> Result<Value> {
        self.capabilities.check_request(&self.reference, request)?;
        if matches!(request.reasoning, norte_core::ReasoningRequest::Budget(_)) {
            return Err(norte_core::Error::Capability {
                model: self.reference.clone(),
                feature: format!("reasoning token budget on wire {}", self.profile.wire),
            });
        }
        // A model without reasoning already satisfies the disabled mode.
        let mut without_reasoning;
        let request = if request.reasoning == norte_core::ReasoningRequest::Disabled
            && !self.capabilities.reasoning.supported
        {
            without_reasoning = request.clone();
            without_reasoning.reasoning = norte_core::ReasoningRequest::Automatic;
            &without_reasoning
        } else {
            request
        };
        self.profile.check_wire_params(
            &self.reference,
            &request.params,
            &[
                SupportedParam::Temperature,
                SupportedParam::TopP,
                SupportedParam::MaxOutputTokens,
            ],
        )?;
        request::build_with_quirks(&self.reference, &self.continuity, quirks, request)
    }
}

#[async_trait::async_trait]
impl Model for OpenAiResponses {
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
        let path = self
            .profile
            .endpoint_for(&self.reference, Endpoint::Responses)?;
        let sse = self.client.send_sse(&self.profile, &path, &body).await?;
        Ok(self.decode_stream(sse))
    }

    #[cfg(target_arch = "wasm32")]
    async fn stream(&self, _request: ModelRequest) -> Result<ModelStream> {
        Err(norte_core::Error::Capability {
            model: self.reference.clone(),
            feature: "the shared HTTP transport on wasm32; use `request_and_decode` with a host transport"
                .to_owned(),
        })
    }
}

impl OpenAiResponses {
    /// Opens the vendor stream's neutral events: the body this adapter would
    /// `POST`, and the decoder that maps an opened [`norte_http::SseStream`]
    /// into [`StreamEvent`](norte_core::StreamEvent)s.
    ///
    /// It is the two halves [`stream`](Model::stream) is made of, exposed for a
    /// host that opens the stream itself (a wasm host with its own HTTP client)
    /// or that wants to audit the body without sending it:
    /// ```ignore
    /// let (body, decode) = model.request_and_decode(&request)?;
    /// let sse = my_transport.stream(&profile, &path, &body).await?;
    /// let events = decode(sse);
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a codec error when the request cannot be expressed on this wire.
    pub fn request_and_decode(
        &self,
        request: &ModelRequest,
    ) -> Result<(Value, impl FnOnce(norte_http::SseStream) -> ModelStream)> {
        let body = self.request_body(request)?;
        Ok((body, move |sse| self.decode_stream(sse)))
    }
}
