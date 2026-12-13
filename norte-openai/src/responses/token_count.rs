//! Count the actual encoded prompt through the native model endpoint.
use super::{OpenAiResponses, ResponsesOptions, request::Mode};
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
        self.count_with_options(request, ResponsesOptions::default())
            .await
    }
}

impl OpenAiResponses {
    /// Count input tokens using the same native context as generation.
    /// Response storage has no effect on token counting.
    ///
    /// # Errors
    ///
    /// Returns validation, transport or provider errors.
    pub async fn count_with_options(
        &self,
        request: &ModelRequest,
        options: ResponsesOptions<'_>,
    ) -> Result<u64> {
        validate_model(self.reference(), request)?;
        let body = self.prepare(
            request,
            self.binding.profile().quirks(),
            Mode::Count(options),
        )?;
        let path = self
            .binding
            .profile()
            .endpoint_for(self.binding.reference(), Endpoint::CountTokens)?;
        let request = HttpRequest::post_json(self.binding.profile(), &path, &body)?;
        let response =
            norte_http::ported::check_status(self.binding.transport().send(request).await?).await?;
        Ok(norte_http::ported::read_dto::<Count>(response)
            .await?
            .input_tokens)
    }
}
