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
    ContinuityAdapter, FinishReason, GenerationCapabilities, Model, ModelRef, ModelRequest,
    ModelStream, Result, SupportedParam, WireFamily,
};
use norte_http::{
    Endpoint, GenerationWire, HttpRequest, HttpTransport, ModelBinding, Quirk, Quirks, SseStream,
    ThinkingControl, VendorProfile,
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
    binding: ModelBinding,
    capabilities: GenerationCapabilities,
    continuity: AnthropicContinuity,
}

#[async_trait::async_trait]
impl Model for AnthropicMessages {
    fn reference(&self) -> &ModelRef {
        self.binding.reference()
    }

    fn capabilities(&self) -> &GenerationCapabilities {
        &self.capabilities
    }

    fn continuity(&self) -> &dyn ContinuityAdapter {
        &self.continuity
    }

    async fn stream(&self, request: ModelRequest) -> Result<ModelStream> {
        let body = self.request_body(&request)?;
        let path = self
            .binding
            .profile()
            .endpoint_for(self.binding.reference(), Endpoint::Inference)?;
        let sse = norte_http::ported::open_stream(
            self.binding.transport().as_ref(),
            self.binding.profile(),
            &path,
            &body,
        )
        .await?;
        Ok(self.decode_stream(sse))
    }
}

impl AnthropicMessages {
    /// Builds the Messages codec over a validated service/model binding.
    ///
    /// # Errors
    /// Rejects a foreign wire family or quirks this codec cannot apply.
    pub fn new(binding: ModelBinding, capabilities: GenerationCapabilities) -> Result<Self> {
        if !binding.profile().wire().matches_any(&[WIRE_MESSAGES]) {
            return Err(norte_core::Error::InvalidInput(format!(
                "anthropic messages requires wire {WIRE_MESSAGES}, received {}",
                binding.profile().wire()
            )));
        }
        binding.profile().validate_quirks(Self::supports)?;
        let continuity =
            AnthropicContinuity::new(WireFamily::new(WIRE_MESSAGES)?, binding.reference().clone());
        Ok(Self {
            binding,
            capabilities,
            continuity,
        })
    }

    /// The quirks this wire honours: omitting a cache marker, renaming a usage
    /// counter, and the thinking shapes it can express. Its thinking object is
    /// its own, so a control that would reshape it is refused at construction.
    #[must_use]
    pub fn supports(quirk: &Quirk) -> bool {
        matches!(
            quirk,
            Quirk::NoPromptCacheBreakpoints
                | Quirk::UsageFieldAliases { .. }
                | Quirk::ThinkingControl(ThinkingControl::None)
                | Quirk::MediaByReference
                | Quirk::ReasoningEffortMap(_)
        )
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
}

impl GenerationWire for AnthropicMessages {
    type WireStream = SseStream;

    fn profile_quirks(&self) -> &Quirks {
        self.binding.profile().quirks()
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

    fn decode_stream(&self, sse: SseStream) -> ModelStream {
        stream::map(
            sse,
            self.continuity.clone(),
            self.binding.profile().quirks(),
        )
    }
}

impl AnthropicMessages {
    fn prepare_generation(
        &self,
        request: &ModelRequest,
        quirks: &Quirks,
        mode: request::Mode,
    ) -> Result<request::Prepared> {
        self.capabilities
            .check_request(self.binding.reference(), request)?;
        if request.params.logprobs.is_some() {
            return Err(norte_core::Error::Capability {
                model: self.binding.reference().clone(),
                feature: "log probabilities on the Messages wire".to_owned(),
            });
        }
        self.binding.profile().check_wire_params(
            self.binding.reference(),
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
            self.binding.reference(),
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
        self.prepare_generation(
            request,
            self.binding.profile().quirks(),
            request::Mode::Batch,
        )
    }

    /// Counts the tokens a request would consume, using the vendor's
    /// `messages/count_tokens` endpoint so context limits can be checked before
    /// the call.
    ///
    /// It is not part of [`GenerationWire`] because it is not an operation every
    /// wire has: the endpoint and its body are this vendor's.
    ///
    /// # Errors
    ///
    /// Returns an error when the request cannot be expressed on this wire or the
    /// endpoint fails.
    pub async fn count_tokens(&self, request: &ModelRequest) -> Result<u64> {
        let body = request::prepare(
            self.binding.reference(),
            &self.continuity,
            &self.capabilities,
            request,
            self.binding.profile().quirks(),
            request::Mode::Count,
        )?;
        let path = self
            .binding
            .profile()
            .endpoint_for(self.binding.reference(), Endpoint::CountTokens)?;
        let sent = self.binding.transport().send(HttpRequest::post_json(
            self.binding.profile(),
            &path,
            &body,
        )?);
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
