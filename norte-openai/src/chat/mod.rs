mod request;
mod stream;
mod types;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzChat;

use std::sync::Arc;

use norte_core::{
    Capabilities, ContinuityAdapter, Model, ModelRef, ModelRequest, ModelStream, Result, WireFamily,
};
use norte_http::{
    Endpoint, HttpTransport, MaxTokensField, Quirk, Quirks, SseStream, ThinkingControl,
    VendorProfile, WireAdapter,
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
    reference: ModelRef,
    capabilities: Capabilities,
    profile: VendorProfile,
    /// The transport every call goes through: the target's default, or one a
    /// host installed.
    transport: Arc<dyn HttpTransport>,
    continuity: OpenAiContinuity,
}

#[async_trait::async_trait]
impl Model for OpenAiChat {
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
        let body = self.prepare(&request, self.profile.quirks(), request::Mode::Stream)?;
        let path = self
            .profile
            .endpoint_for(&self.reference, Endpoint::Inference)?;
        let sse =
            norte_http::ported::open_stream(self.transport.as_ref(), &self.profile, &path, &body)
                .await?;
        Ok(self.decode_stream(sse))
    }
}

impl WireAdapter for OpenAiChat {
    fn supports(quirk: &Quirk) -> bool {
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
                | Quirk::StreamTermination(_)
                | Quirk::StreamUsageMode(_)
                | Quirk::UsageFieldAliases { .. }
                | Quirk::ToolCallArgumentsFormat(_)
                | Quirk::MediaByReference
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
        let family = WireFamily::new(WIRE_CHAT)?;
        Ok(Self {
            continuity: OpenAiContinuity::new(family, reference.clone())
                .with_quirks(profile.quirks()),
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

    fn continuity(&self) -> &dyn ContinuityAdapter {
        &self.continuity
    }

    fn decode_stream(&self, sse: SseStream) -> ModelStream {
        stream::map(sse, self.continuity.clone(), self.profile.quirks())
    }
}

impl OpenAiChat {
    pub(crate) fn batch_request(&self, request: &ModelRequest) -> Result<impl serde::Serialize> {
        self.prepare(request, self.profile.quirks(), request::Mode::Batch)
    }

    fn prepare(
        &self,
        request: &ModelRequest,
        quirks: &Quirks,
        mode: request::Mode,
    ) -> Result<crate::request_extensions::Body<types::ChatBody>> {
        self.capabilities.check_request(&self.reference, request)?;
        // A budget is a capability of the wire only when it has a field for it:
        // the thinking control is that field, so a wire without it refuses.
        let has_budget_field = quirks
            .iter()
            .any(|quirk| matches!(quirk, Quirk::ThinkingControl(ThinkingControl::Budget)));
        if matches!(request.reasoning, norte_core::ReasoningRequest::Budget(_)) && !has_budget_field
        {
            return Err(norte_core::Error::Capability {
                model: self.reference.clone(),
                feature: format!("reasoning token budget on wire {}", self.profile.wire),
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
                model: self.reference.clone(),
                feature: format!(
                    "an effort level on a wire whose thinking field is a token budget ({})",
                    self.profile.wire
                ),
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
        request::prepare(&self.reference, &self.continuity, quirks, request, mode)
    }
}
