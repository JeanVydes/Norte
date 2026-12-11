mod completed;
pub mod content;
pub mod output;
mod request;
mod stream;

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use stream::FuzzGenerate;

use std::sync::Arc;

use norte_core::{
    Capabilities, ContinuityAdapter, Model, ModelRef, ModelRequest, ModelStream, Result,
    SupportedParam, WireFamily,
};
use norte_http::{
    Endpoint, HttpRequest, HttpTransport, Quirk, Quirks, SseStream, VendorProfile, WireAdapter,
};
use serde_json::Value;

use crate::WIRE_GENERATE;
use crate::continuity::GeminiContinuity;

/// The `Gemini` `generateContent` API adapter.
///
/// Streaming is the only primitive: the engine always opens an `SSE` response
/// and reassembles it, so a blocking call is just a collected stream.
#[derive(Clone)]
pub struct GeminiGenerate {
    reference: ModelRef,
    capabilities: Capabilities,
    profile: VendorProfile,
    /// The transport every call goes through: the target's default, or one a
    /// host installed.
    transport: Arc<dyn HttpTransport>,
    continuity: GeminiContinuity,
}

#[async_trait::async_trait]
impl Model for GeminiGenerate {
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

impl WireAdapter for GeminiGenerate {
    /// The quirks this wire honours: the ones that omit a field it would
    /// otherwise write, and the one that renames a usage counter. Its thinking
    /// object and its generation config are its own, so a quirk that would
    /// reshape them is refused at construction.
    fn supports(quirk: &Quirk) -> bool {
        matches!(
            quirk,
            Quirk::NoSeed | Quirk::NoStopSequences | Quirk::UsageFieldAliases { .. }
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
        let family = WireFamily::new(WIRE_GENERATE)?;
        Ok(Self {
            continuity: GeminiContinuity::new(family, reference.clone()),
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
    /// profile declared them: the fields this wire omits when a quirk asks.
    ///
    /// # Errors
    ///
    /// Returns a codec error when a part cannot be expressed on this wire, and a
    /// capability error when the profile does not declare a parameter the
    /// request asks for.
    fn request_body_with_quirks(&self, request: &ModelRequest, quirks: &Quirks) -> Result<Value> {
        self.capabilities.check_request(&self.reference, request)?;
        self.profile.check_wire_params(
            &self.reference,
            &request.params,
            &[
                SupportedParam::Temperature,
                SupportedParam::TopP,
                SupportedParam::TopK,
                SupportedParam::MaxOutputTokens,
                SupportedParam::StopSequences,
                SupportedParam::Seed,
            ],
        )?;
        let reasoning = if self.capabilities.reasoning.supported {
            request.reasoning
        } else {
            norte_core::ReasoningRequest::Automatic
        };
        request::build_with_quirks(
            &self.reference,
            &self.continuity,
            request,
            reasoning,
            quirks,
        )
    }

    fn continuity(&self) -> &dyn ContinuityAdapter {
        &self.continuity
    }

    fn decode_stream(&self, sse: SseStream) -> ModelStream {
        stream::map(sse, self.continuity.clone(), self.profile.quirks())
    }
}

impl GeminiGenerate {
    /// Counts the tokens a request would consume, using the vendor's
    /// `countTokens` endpoint so context limits can be checked before the call.
    ///
    /// It is not part of [`WireAdapter`] because it is not an operation every
    /// wire has: the endpoint and its body are this vendor's.
    ///
    /// # Errors
    ///
    /// Returns an error when the request cannot be expressed on this wire or the
    /// endpoint fails.
    pub async fn count_tokens(&self, request: &ModelRequest) -> Result<u64> {
        #[derive(serde::Deserialize)]
        struct Count {
            #[serde(rename = "totalTokens")]
            total_tokens: u64,
        }
        norte_core::token_count::validate_model(&self.reference, request)?;
        let body = request::count_body(&self.reference, self.request_body(request)?)?;
        let path = self
            .profile
            .endpoint_for(&self.reference, Endpoint::CountTokens)?;
        let sent = self
            .transport
            .send(HttpRequest::post_json(&self.profile, &path, &body)?);
        let response = norte_http::ported::check_status(sent.await?).await?;
        Ok(norte_http::ported::read_dto::<Count>(response)
            .await?
            .total_tokens)
    }

    /// Creates an explicit cached content from `request` and returns its
    /// resource name (for example `cachedContents/abc`).
    ///
    /// Gemini also caches prompt prefixes implicitly, which is what the adapter
    /// relies on by default. This is the opt-in explicit API; the returned name
    /// is sent on a turn as the `google.gemini:cachedContent` vendor extension
    /// (FR-ENG-7), so the cached prefix is served without being re-sent.
    ///
    /// # Errors
    ///
    /// Returns an error when the request cannot be expressed on this wire or the
    /// endpoint fails.
    pub async fn create_cached_content(&self, request: &ModelRequest, ttl: &str) -> Result<String> {
        let body = request::build_cache(&self.reference, &self.continuity, request, ttl)?;
        let sent = self.transport.send(HttpRequest::post_json(
            &self.profile,
            "cachedContents",
            &body,
        )?);
        let response = norte_http::ported::check_status(sent.await?).await?;
        let response = norte_http::ported::read_json(response).await?;
        response
            .get("name")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                norte_core::Error::Codec(
                    "gemini wire: cachedContents response has no name".to_owned(),
                )
            })
    }
}
