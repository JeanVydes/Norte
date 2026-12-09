mod request;
mod stream;
mod types;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzResponses;

use std::sync::Arc;

use norte_core::{
    Capabilities, ContinuityAdapter, Model, ModelRef, ModelRequest, ModelStream, Result,
    SupportedParam, WireFamily,
};
use norte_http::{Endpoint, HttpTransport, Quirk, Quirks, SseStream, VendorProfile, WireAdapter};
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
    /// The transport every call goes through: the target's default, or one a
    /// host installed.
    transport: Arc<dyn HttpTransport>,
    continuity: OpenAiContinuity,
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

    async fn stream(&self, request: ModelRequest) -> Result<ModelStream> {
        let body = self.request_body(&request)?;
        let path = self
            .profile
            .endpoint_for(&self.reference, Endpoint::Responses)?;
        let sse =
            norte_http::ported::open_stream(self.transport.as_ref(), &self.profile, &path, &body)
                .await?;
        Ok(self.decode_stream(sse))
    }
}

impl WireAdapter for OpenAiResponses {
    fn supports(quirk: &Quirk) -> bool {
        matches!(
            quirk,
            Quirk::NoPromptCacheKey | Quirk::NoPromptCacheBreakpoints
        )
    }
    type Capabilities = Capabilities;
    type WireStream = SseStream;

    fn new(
        reference: ModelRef,
        profile: VendorProfile,
        capabilities: Capabilities,
    ) -> Result<Self> {
        profile.validate_quirks(Self::supports)?;
        let family = WireFamily::new(WIRE_RESPONSES)?;
        Ok(Self {
            continuity: OpenAiContinuity::new(family, reference.clone()),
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

    /// The exact JSON body for `request`, with `quirks` applied as if the
    /// profile declared them.
    ///
    /// # Errors
    ///
    /// Returns a codec error when a part cannot be expressed on this wire, or a
    /// capability error when structured output or reasoning effort (including
    /// vendor extensions) conflicts with the profile's quirks, or when the
    /// profile does not declare a parameter the request asks for.
    fn request_body_with_quirks(&self, request: &ModelRequest, quirks: &Quirks) -> Result<Value> {
        Ok(serde_json::to_value(self.prepare(
            request,
            quirks,
            request::Mode::Stream,
        )?)?)
    }

    fn continuity(&self) -> &dyn ContinuityAdapter {
        &self.continuity
    }

    fn decode_stream(&self, sse: SseStream) -> ModelStream {
        stream::map(sse, self.continuity.clone())
    }
}

impl OpenAiResponses {
    /// Native row body for a file-backed Responses job. No streaming fields
    /// are serialized; explicitly requested streaming extensions are errors.
    pub(crate) fn batch_request(&self, request: &ModelRequest) -> Result<impl serde::Serialize> {
        self.prepare(request, self.profile.quirks(), request::Mode::Batch)
    }

    fn prepare(
        &self,
        request: &ModelRequest,
        quirks: &Quirks,
        mode: request::Mode,
    ) -> Result<request::Prepared> {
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
        request::prepare(&self.reference, &self.continuity, quirks, request, mode)
    }
}

mod token_count;
