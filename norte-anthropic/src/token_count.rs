//! Native input counting via this adapter's counting endpoint.
use crate::messages::AnthropicMessages;
use norte_core::{
    Model, ModelRef, ModelRequest, Result,
    token_count::{TokenCounter, validate_model},
};

#[async_trait::async_trait]
impl TokenCounter for AnthropicMessages {
    fn count_model(&self) -> &ModelRef {
        self.reference()
    }

    async fn count_input_tokens(&self, request: &ModelRequest) -> Result<u64> {
        validate_model(self.reference(), request)?;
        self.count_tokens(request).await
    }
}
