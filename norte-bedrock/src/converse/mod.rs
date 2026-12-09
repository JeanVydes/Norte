//! The `Converse` surface: the adapter, its request encoding, its stream
//! decoding and the shapes both sides use.

mod request;
mod stream;
mod types;

use std::sync::Arc;

use norte_core::{
    Capabilities, ContinuityAdapter, Model, ModelRef, ModelRequest, ModelStream, Result, WireFamily,
};
use norte_http::{
    Endpoint, HttpRequest, HttpTransport, Quirk, Quirks, ThinkingControl, VendorProfile,
    WireAdapter,
};
use serde_json::Value;

use crate::WIRE_CONVERSE;
use crate::continuity::BedrockContinuity;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzConverse;
pub use stream::{EventStreamEvent, Limits, WireStream};

/// Decodes an opened `ConverseStream` response under explicit stream limits.
///
/// It is [`WireAdapter::decode_stream`] with the limits a request would carry:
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
        adapter.profile.quirks(),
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
    reference: ModelRef,
    capabilities: Capabilities,
    profile: VendorProfile,
    /// The transport every call goes through: the target's default, or one a
    /// host installed.
    transport: Arc<dyn HttpTransport>,
    continuity: BedrockContinuity,
}

#[async_trait::async_trait]
impl Model for BedrockConverse {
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
        let mut http = HttpRequest::post_json(&self.profile, &path, &body)?;
        "application/vnd.amazon.eventstream".clone_into(&mut http.accept);
        let response = self.transport.send(http).await?;
        let response = norte_http::ported::check_status(response).await?;
        let stream = EventStreamEvent::stream_of(response);
        Ok(stream::map(
            stream,
            self.continuity.clone(),
            self.profile.quirks(),
            &request.limits,
        ))
    }
}

impl WireAdapter for BedrockConverse {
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
    fn supports(quirk: &Quirk) -> bool {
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

    type Capabilities = Capabilities;
    type WireStream = WireStream;

    fn new(
        reference: ModelRef,
        profile: VendorProfile,
        capabilities: Capabilities,
    ) -> Result<Self> {
        profile.validate_quirks(Self::supports)?;
        let family = WireFamily::new(WIRE_CONVERSE)?;
        Ok(Self {
            continuity: BedrockContinuity::new(family, reference.clone())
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

    fn continuity(&self) -> &dyn ContinuityAdapter {
        &self.continuity
    }

    fn decode_stream(&self, stream: Self::WireStream) -> ModelStream {
        stream::map(
            stream,
            self.continuity.clone(),
            self.profile.quirks(),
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
        self.capabilities.check_request(&self.reference, request)?;
        self.profile.check_wire_params(
            &self.reference,
            &request.params,
            &[
                norte_core::SupportedParam::Temperature,
                norte_core::SupportedParam::TopP,
                norte_core::SupportedParam::MaxOutputTokens,
                norte_core::SupportedParam::StopSequences,
            ],
        )?;
        request::prepare(&self.reference, &self.continuity, quirks, request)
    }
}

mod token_count;
