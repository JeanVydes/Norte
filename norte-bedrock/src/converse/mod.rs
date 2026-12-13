//! The `Converse` surface: the adapter, its request encoding, its stream
//! decoding and the shapes both sides use.

mod request;
mod stream;
mod types;

use norte_core::{
    ContinuityAdapter, GenerationCapabilities, Model, ModelRef, ModelRequest, ModelStream, Result,
    WireFamily,
};
use norte_http::{
    Endpoint, GenerationWire, HttpRequest, HttpTransport, ModelBinding, Quirk, Quirks,
    ThinkingControl, VendorProfile,
};
use serde_json::Value;
use std::sync::Arc;

use crate::WIRE_CONVERSE;
use crate::continuity::BedrockContinuity;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzConverse;
pub use stream::{EventStreamEvent, Limits, WireStream};

/// Decodes an opened `ConverseStream` response under explicit stream limits.
///
/// It is [`GenerationWire::decode_stream`] with the limits a request would carry:
/// the adapter port has no request beside the stream, so a host that wants its
/// own `StreamLimits` to bound the decoder's state calls this.
///
/// # Errors
///
/// Returns what building the adapter returns.
pub fn decode(
    adapter: &BedrockConverse,
    stream: WireStream,
    limits: &norte_core::StreamLimits,
) -> ModelStream {
    stream::map(
        stream,
        adapter.continuity.clone(),
        adapter.binding.profile().quirks(),
        limits,
    )
}

/// The `Amazon Bedrock` `Converse` adapter.
///
/// Streaming is the only primitive: `ConverseStream` is opened for every turn
/// and the engine reassembles it, so a blocking answer is a collected stream.
/// The endpoint's `Accept` is `application/vnd.amazon.eventstream`, and the
/// body is the AWS `EventStream` framing rather than `SSE`.
#[derive(Clone)]
pub struct BedrockConverse {
    binding: ModelBinding,
    capabilities: GenerationCapabilities,
    continuity: BedrockContinuity,
}

#[async_trait::async_trait]
impl Model for BedrockConverse {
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
        let mut http = HttpRequest::post_json(self.binding.profile(), &path, &body)?;
        "application/vnd.amazon.eventstream".clone_into(&mut http.accept);
        let response = self.binding.transport().send(http).await?;
        let response = norte_http::ported::check_status(response).await?;
        let stream = EventStreamEvent::stream_of(response);
        Ok(stream::map(
            stream,
            self.continuity.clone(),
            self.binding.profile().quirks(),
            &request.limits,
        ))
    }
}

impl BedrockConverse {
    /// Builds the Converse codec over a validated service/model binding.
    ///
    /// # Errors
    /// Rejects a foreign wire family or quirks this codec cannot apply.
    pub fn new(binding: ModelBinding, capabilities: GenerationCapabilities) -> Result<Self> {
        if !binding.profile().wire().matches_any(&[WIRE_CONVERSE]) {
            return Err(norte_core::Error::InvalidInput(format!(
                "bedrock converse requires wire {WIRE_CONVERSE}, received {}",
                binding.profile().wire()
            )));
        }
        binding.profile().validate_quirks(Self::supports)?;
        let continuity =
            BedrockContinuity::new(WireFamily::new(WIRE_CONVERSE)?, binding.reference().clone())
                .with_quirks(binding.profile().quirks());
        Ok(Self {
            binding,
            capabilities,
            continuity,
        })
    }

    /// The quirks this wire honours, and what each one changes:
    ///
    /// - [`Quirk::NoStopSequences`]: the model rejects `stopSequences`, so they
    ///   are omitted instead of sent and refused.
    /// - [`Quirk::NoSeed`]: `Converse` has no seed field at all, so a profile
    ///   may say so and a seed is then a capability error rather than a
    ///   silently dropped parameter.
    /// - [`Quirk::NoPromptCacheBreakpoints`]: the model takes no `cachePoint`,
    ///   so the boundaries are not placed.
    /// - [`Quirk::ReasoningEffortMap`]: `outputConfig.effort` spells the levels
    ///   differently.
    /// - [`Quirk::ReasoningReplay`]: when a signed block is resent.
    /// - [`Quirk::UsageFieldAliases`]: the usage counters' vendor names.
    /// - [`Quirk::MediaByReference`]: media must be an `S3` location, never
    ///   inline bytes.
    /// - [`Quirk::ThinkingControl`]: a `None` says the model has no thinking
    ///   field, so a request to disable reasoning is refused; a `Field` names
    ///   the model's own control in `additionalModelRequestFields`.
    ///
    /// A budget control is not accepted: `Converse` has no budget field, and a
    /// model's own is an extension, not a wire shape.
    #[must_use]
    pub fn supports(quirk: &Quirk) -> bool {
        matches!(
            quirk,
            Quirk::NoStopSequences
                | Quirk::NoSeed
                | Quirk::NoPromptCacheBreakpoints
                | Quirk::ReasoningEffortMap(_)
                | Quirk::ReasoningReplay(_)
                | Quirk::UsageFieldAliases { .. }
                | Quirk::MediaByReference
                | Quirk::ThinkingControl(ThinkingControl::None | ThinkingControl::Field { .. })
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

impl GenerationWire for BedrockConverse {
    type WireStream = WireStream;

    fn profile_quirks(&self) -> &Quirks {
        self.binding.profile().quirks()
    }

    /// The exact JSON body for `request`, with `quirks` applied as if the
    /// profile declared them.
    ///
    /// # Errors
    ///
    /// Returns a capability error when the model cannot do what the request
    /// asks, or when the wire has no field for a requested control, and a codec
    /// error when a part cannot be expressed.
    fn request_body_with_quirks(&self, request: &ModelRequest, quirks: &Quirks) -> Result<Value> {
        Ok(serde_json::to_value(self.prepare(request, quirks)?)?)
    }

    fn decode_stream(&self, stream: Self::WireStream) -> ModelStream {
        stream::map(
            stream,
            self.continuity.clone(),
            self.binding.profile().quirks(),
            &norte_core::StreamLimits::default(),
        )
    }
}

impl BedrockConverse {
    fn prepare(
        &self,
        request: &ModelRequest,
        quirks: &Quirks,
    ) -> Result<types::request::ConverseRequest> {
        self.capabilities
            .check_request(self.binding.reference(), request)?;
        self.binding.profile().check_wire_params(
            self.binding.reference(),
            &request.params,
            &[
                norte_core::SupportedParam::Temperature,
                norte_core::SupportedParam::TopP,
                norte_core::SupportedParam::MaxOutputTokens,
                norte_core::SupportedParam::StopSequences,
            ],
        )?;
        request::prepare(self.binding.reference(), &self.continuity, quirks, request)
    }
}

mod token_count;
