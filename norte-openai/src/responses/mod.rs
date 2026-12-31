mod request;
mod stream;
mod types;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzResponses;

use std::sync::Arc;

use norte_core::{
    ContinuityAdapter, GenerationCapabilities, Message, Model, ModelRef, ModelRequest, ModelStream,
    Result, SupportedParam, WireFamily,
};
use norte_http::{
    Endpoint, GenerationWire, HttpTransport, ModelBinding, Quirk, Quirks, SseStream, VendorProfile,
};
use serde_json::Value;

use crate::WIRE_RESPONSES;
use crate::continuity::OpenAiContinuity;

/// Provider-managed context to prepend to a Responses request.
#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsesContinuation<'a> {
    /// Continue from an existing response ID, as emitted in response metadata.
    PreviousResponseId(&'a str),
    /// Append the request and response items to an existing conversation.
    Conversation(&'a str),
}

impl ResponsesContinuation<'_> {
    fn validate(self) -> Result<()> {
        let id = match self {
            Self::PreviousResponseId(id) | Self::Conversation(id) => id,
        };
        if id.is_empty() || id.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
            return Err(norte_core::Error::InvalidInput(
                "invalid Responses continuation identifier".into(),
            ));
        }
        Ok(())
    }
}

/// Host-controlled options for one Responses generation.
#[derive(Clone, Copy, Default)]
pub struct ResponsesOptions<'a> {
    /// Save the response at the provider so the host can reference it later.
    pub store: bool,
    /// Use provider-managed history. Supply only new messages in the request.
    /// Conversations persist their items independently of response storage.
    pub continuation: Option<ResponsesContinuation<'a>>,
    /// Earlier assistant messages used to recover provider tool-call IDs
    /// when new input contains replies. These messages are never sent.
    pub tool_call_history: &'a [Message],
}

/// The `OpenAI` Responses API adapter.
///
/// Streaming is the only primitive: the engine always opens an `SSE` response
/// and reassembles it, so a blocking call is just a collected stream.
#[derive(Clone)]
pub struct OpenAiResponses {
    binding: ModelBinding,
    capabilities: GenerationCapabilities,
    continuity: OpenAiContinuity,
}

#[async_trait::async_trait]
impl Model for OpenAiResponses {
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
        self.stream_with_options(request, ResponsesOptions::default())
            .await
    }
}

impl OpenAiResponses {
    /// Builds the Responses codec over a validated service/model binding.
    ///
    /// # Errors
    /// Rejects a foreign wire family or quirks this codec cannot apply.
    pub fn new(binding: ModelBinding, capabilities: GenerationCapabilities) -> Result<Self> {
        if !binding.profile().wire().matches_any(&[WIRE_RESPONSES]) {
            return Err(norte_core::Error::InvalidInput(format!(
                "openai responses requires wire {WIRE_RESPONSES}, received {}",
                binding.profile().wire()
            )));
        }
        binding.profile().validate_quirks(Self::supports)?;
        let continuity = OpenAiContinuity::new(
            WireFamily::new(WIRE_RESPONSES)?,
            binding.reference().clone(),
        );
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
        Endpoint::Responses
    }

    /// Whether the Responses codec implements `quirk`.
    #[must_use]
    pub fn supports(quirk: &Quirk) -> bool {
        matches!(
            quirk,
            Quirk::NoPromptCacheKey | Quirk::NoPromptCacheBreakpoints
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

impl GenerationWire for OpenAiResponses {
    type WireStream = SseStream;

    fn profile_quirks(&self) -> &Quirks {
        self.binding.profile().quirks()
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
            request::Mode::Stream(ResponsesOptions::default()),
        )?)?)
    }

    fn decode_stream(&self, sse: SseStream) -> ModelStream {
        stream::map(sse, self.continuity.clone())
    }
}

impl OpenAiResponses {
    /// Stream a Responses request using explicit storage and continuation options.
    /// Read the response ID from the response metadata event.
    ///
    /// # Errors
    ///
    /// Returns validation, transport or provider errors. A rejected continuation
    /// is returned to the host without rebuilding or replaying the request.
    pub async fn stream_with_options(
        &self,
        request: ModelRequest,
        options: ResponsesOptions<'_>,
    ) -> Result<ModelStream> {
        self.capabilities.validate_request(&request)?;
        let body = self.prepare(
            &request,
            self.binding.profile().quirks(),
            request::Mode::Stream(options),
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

    /// Native row body for a file-backed Responses job. No streaming fields
    /// are serialized; explicitly requested streaming extensions are errors.
    pub(crate) fn batch_request(&self, request: &ModelRequest) -> Result<impl serde::Serialize> {
        self.prepare(
            request,
            self.binding.profile().quirks(),
            request::Mode::Batch,
        )
    }

    fn prepare<'a>(
        &self,
        request: &ModelRequest,
        quirks: &Quirks,
        mode: request::Mode<'a>,
    ) -> Result<request::Prepared<'a>> {
        if request.model != *self.binding.reference() {
            return Err(norte_core::Error::InvalidInput(
                "Responses request model differs from its bound model".into(),
            ));
        }
        self.capabilities
            .check_request(self.binding.reference(), request)?;
        if matches!(request.reasoning, norte_core::ReasoningRequest::Budget(_)) {
            return Err(norte_core::Error::Capability {
                model: self.binding.reference().clone(),
                feature: format!(
                    "reasoning token budget on wire {}",
                    self.binding.profile().wire()
                ),
            });
        }
        let reasoning = match request.reasoning {
            norte_core::ReasoningRequest::Disabled
                if !self.capabilities.reasoning().supported() =>
            {
                norte_core::ReasoningRequest::Automatic
            }
            norte_core::ReasoningRequest::Automatic => self
                .capabilities
                .reasoning()
                .default_effort()
                .map_or(norte_core::ReasoningRequest::Automatic, |level| {
                    norte_core::ReasoningRequest::Effort(level)
                }),
            reasoning => reasoning,
        };
        self.binding.profile().check_wire_params(
            self.binding.reference(),
            &request.params,
            &[
                SupportedParam::Temperature,
                SupportedParam::TopP,
                SupportedParam::MaxOutputTokens,
            ],
        )?;
        let include_encrypted = self.capabilities.reasoning().supported()
            && request.reasoning != norte_core::ReasoningRequest::Disabled;
        request::prepare(
            self.binding.reference(),
            &self.continuity,
            quirks,
            request,
            reasoning,
            include_encrypted,
            mode,
        )
    }
}

mod token_count;
