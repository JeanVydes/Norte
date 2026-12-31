mod request;
mod stream;
mod types;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzChat;

use std::sync::Arc;

use norte_core::{
    ContinuityAdapter, GenerationCapabilities, Model, ModelRef, ModelRequest, ModelStream, Result,
    WireFamily,
};
use norte_http::{
    Endpoint, GenerationWire, HttpTransport, MaxTokensField, ModelBinding, Quirk, Quirks,
    SseStream, StreamTermination, ThinkingControl, VendorProfile,
};
use serde_json::Value;

use crate::WIRE_CHAT;
use crate::continuity::OpenAiContinuity;

/// The vendor key under which a streamed audio id is preserved in a media
/// part's metadata, so an assistant turn can be replayed by reference.
pub(crate) const AUDIO_ID_KEY: &str = "openai.audio_id";

/// The `OpenAI` `Chat Completions` adapter.
///
/// The wire for the many compatible vendors that never adopted the Responses
/// API. Reasoning is output-only here, so reasoning parts are not replayed;
/// tool-call ids survive in continuity.
#[derive(Clone)]
pub struct OpenAiChat {
    binding: ModelBinding,
    capabilities: GenerationCapabilities,
    continuity: OpenAiContinuity,
}

#[async_trait::async_trait]
impl Model for OpenAiChat {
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
        self.capabilities.validate_request(&request)?;
        let body = self.prepare(
            &request,
            self.binding.profile().quirks(),
            request::Mode::Stream,
        )?;
        let path = self
            .binding
            .profile()
            .endpoint_for(self.binding.reference(), Self::generation_endpoint())?;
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

impl OpenAiChat {
    /// Builds the native chat codec over a validated service/model binding.
    ///
    /// # Errors
    /// Rejects a foreign wire family or quirks this codec cannot apply.
    pub fn new(binding: ModelBinding, capabilities: GenerationCapabilities) -> Result<Self> {
        if !binding.profile().wire().matches_any(&[WIRE_CHAT]) {
            return Err(norte_core::Error::InvalidInput(format!(
                "openai chat requires wire {WIRE_CHAT}, received {}",
                binding.profile().wire()
            )));
        }
        binding.profile().validate_quirks(Self::supports)?;
        let continuity =
            OpenAiContinuity::new(WireFamily::new(WIRE_CHAT)?, binding.reference().clone())
                .with_quirks(binding.profile().quirks());
        Ok(Self {
            binding,
            capabilities,
            continuity,
        })
    }

    /// The profile endpoint a generation request addresses.
    ///
    /// It is the same association the adapter sends with, exposed so a host can
    /// configure the route without reconstructing a commercial preset.
    #[must_use]
    pub const fn generation_endpoint() -> Endpoint {
        Endpoint::Inference
    }

    /// Whether the chat codec implements `quirk`.
    #[must_use]
    pub fn supports(quirk: &Quirk) -> bool {
        matches!(
            quirk,
            Quirk::NoStreamUsage
                | Quirk::NoPromptCacheKey
                | Quirk::MaxTokensField(
                    MaxTokensField::MaxTokens | MaxTokensField::MaxCompletionTokens
                )
                | Quirk::ReasoningEffortMap(_)
                | Quirk::ThinkingControl(_)
                | Quirk::NoSeed
                | Quirk::NoStopSequences
                | Quirk::AssistantContentRequired
                | Quirk::ToolResultNameRequired
                | Quirk::ToolCallIndexOptional
                | Quirk::ToolCallContinuityField { .. }
                | Quirk::ReasoningFormat(_)
                | Quirk::ReasoningReplay(_)
                | Quirk::StreamTermination(
                    StreamTermination::SentinelRequired
                        | StreamTermination::FinishEventRequired
                        | StreamTermination::Eof
                )
                | Quirk::StreamUsageMode(_)
                | Quirk::UsageFieldAliases { .. }
                | Quirk::ToolCallArgumentsFormat(_)
                | Quirk::MediaByReference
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

impl GenerationWire for OpenAiChat {
    type WireStream = SseStream;

    fn profile_quirks(&self) -> &Quirks {
        self.binding.profile().quirks()
    }

    /// The exact JSON body for `request`, with `quirks` applied as if the
    /// profile declared them: what makes a wire's fields follow a quirk is the
    /// wire's own decision, in `request::prepare`.
    ///
    /// # Errors
    ///
    /// Returns a codec error when a part cannot be expressed on this wire, or a
    /// capability error when a field the quirks forbid was requested.
    fn request_body_with_quirks(&self, request: &ModelRequest, quirks: &Quirks) -> Result<Value> {
        Ok(serde_json::to_value(self.prepare(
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

impl OpenAiChat {
    pub(crate) fn batch_request(&self, request: &ModelRequest) -> Result<impl serde::Serialize> {
        self.prepare(
            request,
            self.binding.profile().quirks(),
            request::Mode::Batch,
        )
    }

    fn prepare(
        &self,
        request: &ModelRequest,
        quirks: &Quirks,
        mode: request::Mode,
    ) -> Result<crate::request_extensions::Body<types::ChatBody>> {
        self.capabilities
            .check_request(self.binding.reference(), request)?;
        // A budget is a capability of the wire only when it has a field for it:
        // the thinking control is that field, so a wire without it refuses.
        let has_budget_field = quirks
            .iter()
            .any(|quirk| matches!(quirk, Quirk::ThinkingControl(ThinkingControl::Budget)));
        if matches!(request.reasoning, norte_core::ReasoningRequest::Budget(_)) && !has_budget_field
        {
            return Err(norte_core::Error::Capability {
                model: self.binding.reference().clone(),
                feature: format!(
                    "reasoning token budget on wire {}",
                    self.binding.profile().wire()
                ),
            });
        }
        // An effort is not a budget: a wire whose only thinking field is a
        // budget object cannot express one, and writing the object without a
        // budget would drop the effort instead of sending anything.
        if matches!(request.reasoning, norte_core::ReasoningRequest::Effort(_))
            && quirks
                .iter()
                .any(|quirk| matches!(quirk, Quirk::ThinkingControl(ThinkingControl::Budget)))
        {
            return Err(norte_core::Error::Capability {
                model: self.binding.reference().clone(),
                feature: format!(
                    "an effort level on a wire whose thinking field is a token budget ({})",
                    self.binding.profile().wire()
                ),
            });
        }
        // An unspecified effort takes the declared default; a model without
        // reasoning already satisfies the disabled mode.
        let mut adjusted;
        let request = match request.reasoning {
            norte_core::ReasoningRequest::Automatic => {
                match self.capabilities.reasoning().default_effort() {
                    Some(level) => {
                        adjusted = request.clone();
                        adjusted.reasoning = norte_core::ReasoningRequest::Effort(level);
                        &adjusted
                    }
                    None => request,
                }
            }
            norte_core::ReasoningRequest::Disabled
                if !self.capabilities.reasoning().supported() =>
            {
                adjusted = request.clone();
                adjusted.reasoning = norte_core::ReasoningRequest::Automatic;
                &adjusted
            }
            _ => request,
        };
        let replay_reasoning = self.capabilities.reasoning().supported()
            && request.reasoning != norte_core::ReasoningRequest::Disabled;
        request::prepare(
            self.binding.reference(),
            &self.continuity,
            quirks,
            request,
            replay_reasoning,
            mode,
        )
    }
}
