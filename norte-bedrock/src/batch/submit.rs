//! Typed Bedrock control-plane submission.
use super::{BedrockBatch, BedrockBatchInput, dto, s3};
use norte_core::{
    Error, Result,
    batch::{BatchJob, NativeBatch},
};
use norte_http::{Endpoint, HttpRequest};

#[async_trait::async_trait]
impl NativeBatch for BedrockBatch {
    type Input = BedrockBatchInput;
    async fn submit(&self, input: Self::Input) -> Result<BatchJob> {
        self.validate_wire()?;
        if input.model.provider != *self.service.profile().provider()
            || input.name.trim().is_empty()
            || input.role_arn.trim().is_empty()
        {
            return Err(Error::InvalidInput(
                "invalid batch config or mismatched Bedrock model".into(),
            ));
        }
        let body = dto::Submission {
            job_name: &input.name,
            model_id: input.model.model.as_str(),
            role_arn: &input.role_arn,
            model_invocation_type: input.invocation,
            client_request_token: input.client_token.as_deref(),
            input_data_config: dto::Input {
                s3_input_data_config: dto::Source {
                    s3_uri: s3(&input.input_s3)?,
                    s3_input_format: "JSONL",
                },
            },
            output_data_config: dto::Output {
                s3_output_data_config: dto::Target {
                    s3_uri: s3(&input.output_s3)?,
                },
            },
        };
        self.job(
            self.read(HttpRequest::post_json(
                self.service.profile(),
                &self
                    .service
                    .profile()
                    .endpoint_for(&input.model, Endpoint::BatchSubmit)?,
                &body,
            )?)
            .await?,
        )
    }
}
