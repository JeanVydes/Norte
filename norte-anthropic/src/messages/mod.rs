mod block;
mod citation;
mod completed;
mod provider;
mod usage;

pub use completed::MessageOutput;
pub(crate) use completed::NativeMessage;
mod request;
mod stream;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzMessages;

use std::sync::Arc;

use norte_core::{
    Capabilities, ContinuityAdapter, FinishReason, Model, ModelRef, ModelRequest, ModelStream,
    Result, SupportedParam, WireFamily,
};
use norte_http::{
    Endpoint, HttpRequest, HttpTransport, Quirk, Quirks, SseStream, ThinkingControl, VendorProfile,
    WireAdapter,
};
use serde_json::Value;

use crate::WIRE_MESSAGES;
use crate::continuity::AnthropicContinuity;

/// The `Anthropic` Messages API adapter.
///
/// Streaming is the only primitive: the engine always opens an `SSE` response
/// and reassembles it, so a blocking call is just a collected stream.
#[derive(Clone)]
pub struct AnthropicMessages {
    reference: ModelRef,
    capabilities: Capabilities,
    profile: VendorProfile,
    /// The transport every call goes through: the target's default, or one a
    /// host installed.
    transport: Arc<dyn HttpTransport>,
    continuity: AnthropicContinuity,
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

    async fn stream(&self, request: ModelRequest) -> Result<ModelStream> {
        let body = self.request_body(&request)?;
        let path = self
            .profile
            .endpoint_for(&self.reference, Endpoint::Inference)?;
        let sse =
            norte_http::ported::open_stream(self.transport.as_ref(), &self.profile, &path, &body)
                .await?;
        Ok(self.decode_stream(sse))
    }
}

impl WireAdapter for AnthropicMessages {
    /// The quirks this wire honours: omitting a cache marker, renaming a usage
    /// counter, and the thinking shapes it can express. Its thinking object is
    /// its own, so a control that would reshape it is refused at construction.
    fn supports(quirk: &Quirk) -> bool {
        matches!(
            quirk,
            Quirk::NoPromptCacheBreakpoints
                | Quirk::UsageFieldAliases { .. }
                | Quirk::ThinkingControl(ThinkingControl::None)
                | Quirk::MediaByReference
                | Quirk::ReasoningEffortMap(_)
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
        let family = WireFamily::new(WIRE_MESSAGES)?;
        Ok(Self {
            continuity: AnthropicContinuity::new(family, reference.clone()),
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
    /// Returns a codec error when a part cannot be expressed on this wire, and a
    /// capability error when log probabilities are asked for (this wire has
    /// none) or the profile does not declare a parameter the request asks for.
    fn request_body_with_quirks(&self, request: &ModelRequest, quirks: &Quirks) -> Result<Value> {
        Ok(serde_json::to_value(self.prepare_generation(
            request,
            quirks,
            request::Mode::Stream,
        )?)?)
    }

    fn continuity(&self) -> &dyn ContinuityAdapter {
        &self.continuity
    }

    fn decode_stream(&self, sse: SseStream) -> ModelStream {
        stream::map(sse, self.continuity.clone(), self.profile.quirks())
    }
}

impl AnthropicMessages {
    fn prepare_generation(
        &self,
        request: &ModelRequest,
        quirks: &Quirks,
        mode: request::Mode,
    ) -> Result<request::Prepared> {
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
        request::prepare(
            &self.reference,
            &self.continuity,
            &self.capabilities,
            request,
            quirks,
            mode,
        )
    }
    pub(crate) fn batch_params(
        &self,
        request: &ModelRequest,
    ) -> Result<impl serde::Serialize + use<>> {
        self.prepare_generation(request, self.profile.quirks(), request::Mode::Batch)
    }

    /// Counts the tokens a request would consume, using the vendor's
    /// `messages/count_tokens` endpoint so context limits can be checked before
    /// the call.
    ///
    /// It is not part of [`WireAdapter`] because it is not an operation every
    /// wire has: the endpoint and its body are this vendor's.
    ///
    /// # Errors
    ///
    /// Returns an error when the request cannot be expressed on this wire or the
    /// endpoint fails.
    pub async fn count_tokens(&self, request: &ModelRequest) -> Result<u64> {
        let body = request::prepare(
            &self.reference,
            &self.continuity,
            &self.capabilities,
            request,
            self.profile.quirks(),
            request::Mode::Count,
        )?;
        let path = self
            .profile
            .endpoint_for(&self.reference, Endpoint::CountTokens)?;
        let sent = self
            .transport
            .send(HttpRequest::post_json(&self.profile, &path, &body)?);
        let response = norte_http::ported::check_status(sent.await?).await?;
        Ok(norte_http::ported::read_dto::<InputCount>(response)
            .await?
            .input_tokens)
    }
}

#[derive(serde::Deserialize)]
struct InputCount {
    input_tokens: u64,
}
fn finish_reason(reason: &str) -> FinishReason {
    match reason {
        "end_turn" | "stop_sequence" => FinishReason::Stop,
        "max_tokens" | "model_context_window_exceeded" => FinishReason::Length,
        "tool_use" => FinishReason::ToolCalls,
        "refusal" => FinishReason::Refusal,
        other => FinishReason::Other(other.to_owned()),
    }
}
