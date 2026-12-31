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
    ContinuityAdapter, GenerationCapabilities, Model, ModelRef, ModelRequest, ModelStream, Result,
    SupportedParam, WireFamily,
};
use norte_http::{
    Endpoint, GenerationWire, HttpRequest, HttpTransport, ModelBinding, Quirk, Quirks, SseStream,
    VendorProfile,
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
    binding: ModelBinding,
    capabilities: GenerationCapabilities,
    continuity: GeminiContinuity,
}

#[async_trait::async_trait]
impl Model for GeminiGenerate {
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

impl GeminiGenerate {
    /// Builds the generateContent codec over a validated service/model binding.
    ///
    /// # Errors
    /// Rejects a foreign wire family or quirks this codec cannot apply.
    pub fn new(binding: ModelBinding, capabilities: GenerationCapabilities) -> Result<Self> {
        if !binding.profile().wire().matches_any(&[WIRE_GENERATE]) {
            return Err(norte_core::Error::InvalidInput(format!(
                "gemini generate requires wire {WIRE_GENERATE}, received {}",
                binding.profile().wire()
            )));
        }
        binding.profile().validate_quirks(Self::supports)?;
        let continuity =
            GeminiContinuity::new(WireFamily::new(WIRE_GENERATE)?, binding.reference().clone());
        Ok(Self {
            binding,
            capabilities,
            continuity,
        })
    }

    /// The quirks this wire honours: the ones that omit a field it would
    /// otherwise write, and the one that renames a usage counter. Its thinking
    /// object and its generation config are its own, so a quirk that would
    /// reshape them is refused at construction.
    #[must_use]
    pub fn supports(quirk: &Quirk) -> bool {
        matches!(
            quirk,
            Quirk::NoSeed | Quirk::NoStopSequences | Quirk::UsageFieldAliases { .. }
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

impl GenerationWire for GeminiGenerate {
    type WireStream = SseStream;

    fn profile_quirks(&self) -> &Quirks {
        self.binding.profile().quirks()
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
        self.capabilities
            .check_request(self.binding.reference(), request)?;
        self.binding.profile().check_wire_params(
            self.binding.reference(),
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
        let supported = self.capabilities.reasoning().supported();
        let replay_reasoning =
            supported && request.reasoning != norte_core::ReasoningRequest::Disabled;
        let reasoning = if supported {
            request.reasoning
        } else {
            norte_core::ReasoningRequest::Automatic
        };
        request::build_with_quirks(
            self.binding.reference(),
            &self.continuity,
            request,
            reasoning,
            replay_reasoning,
            quirks,
        )
    }

    fn decode_stream(&self, sse: SseStream) -> ModelStream {
        stream::map(
            sse,
            self.continuity.clone(),
            self.binding.profile().quirks(),
        )
    }
}

impl GeminiGenerate {
    /// Counts the tokens a request would consume, using the vendor's
    /// `countTokens` endpoint so context limits can be checked before the call.
    ///
    /// It is not part of [`GenerationWire`] because it is not an operation every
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
        norte_core::token_count::validate_model(self.binding.reference(), request)?;
        let body = request::count_body(self.binding.reference(), self.request_body(request)?)?;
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
        let body = request::build_cache(self.binding.reference(), &self.continuity, request, ttl)?;
        let sent = self.binding.transport().send(HttpRequest::post_json(
            self.binding.profile(),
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
