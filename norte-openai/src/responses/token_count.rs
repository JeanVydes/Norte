//! Count the actual encoded prompt through the native model endpoint.
use super::{OpenAiResponses, request::Mode};
use norte_core::{
    Model, ModelRef, ModelRequest, Result,
    token_count::{TokenCounter, validate_model},
};
use norte_http::{Endpoint, HttpRequest};

#[derive(serde::Deserialize)]
struct Count {
    #[serde(rename = "input_tokens")]
    input_tokens: u64,
}

#[async_trait::async_trait]
impl TokenCounter for OpenAiResponses {
    fn count_model(&self) -> &ModelRef {
        self.reference()
    }

    async fn count_input_tokens(&self, request: &ModelRequest) -> Result<u64> {
        validate_model(self.reference(), request)?;
        let body = self.prepare(request, self.profile.quirks(), Mode::Count)?;
        let path = self
            .profile
            .endpoint_for(&self.reference, Endpoint::CountTokens)?;
        let request = HttpRequest::post_json(&self.profile, &path, &body)?;
        let response =
            norte_http::ported::check_status(self.transport.send(request).await?).await?;
        Ok(norte_http::ported::read_dto::<Count>(response)
            .await?
            .input_tokens)
    }
}
