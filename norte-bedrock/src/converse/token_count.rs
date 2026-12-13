//! Count the actual encoded prompt through the native model endpoint.
use super::{BedrockConverse, types::request::ConversePrompt};
use norte_core::{
    Model, ModelRef, ModelRequest, Result,
    token_count::{TokenCounter, validate_model},
};
use norte_http::{Endpoint, HttpRequest};

#[derive(serde::Deserialize)]
struct Count {
    #[serde(rename = "inputTokens")]
    input_tokens: u64,
}

#[async_trait::async_trait]
impl TokenCounter for BedrockConverse {
    fn count_model(&self) -> &ModelRef {
        self.reference()
    }

    async fn count_input_tokens(&self, request: &ModelRequest) -> Result<u64> {
        validate_model(self.reference(), request)?;
        let converse = self
            .prepare(request, self.binding.profile().quirks())?
            .prompt;
        let body = CountRequest {
            input: Input { converse },
        };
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

#[derive(serde::Serialize)]
struct Input {
    converse: ConversePrompt,
}
#[derive(serde::Serialize)]
struct CountRequest {
    input: Input,
}
