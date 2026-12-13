//! Ordered Decisions request protocol.
use norte_core::{Result, decision::DecisionRequest};
use norte_http::ported::binding::JsonBinding;
mod request;
use request::encode_request;
/// Native decision adapter using a host-configured endpoint.
pub struct OpenAiDecision(JsonBinding);
impl OpenAiDecision {
    /// Bind the native decision endpoint.
    /// # Errors
    /// Fails if the profile has no matching endpoint.
    pub fn new(binding: JsonBinding) -> Result<Self> {
        binding.check_wire_family(&[crate::WIRE_DECISIONS])?;
        binding.check(norte_http::Endpoint::Decision)?;
        Ok(Self(binding))
    }
}
#[async_trait::async_trait]
impl norte_core::decision::DecisionModel for OpenAiDecision {
    fn reference(&self) -> &norte_core::ModelRef {
        self.0.reference()
    }
    async fn decide(&self, r: DecisionRequest) -> Result<norte_core::decision::DecisionResponse> {
        let body = encode_request(&self.0, &r)?;
        let raw: envelope::Envelope = self
            .0
            .post(norte_http::Endpoint::Decision, &body, self.0.byte_limit())
            .await?;
        raw.finish(&r)
    }
}

mod envelope;
