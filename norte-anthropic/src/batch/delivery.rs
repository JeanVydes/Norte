//! The portable results port uses the scoped native Message Batches endpoint.
use super::AnthropicBatch;
use crate::messages::MessageOutput;
use norte_core::{
    Result,
    batch::{BatchDelivery, BatchResults, ResultLimits},
    operation::JobRef,
};

#[async_trait::async_trait]
impl BatchResults for AnthropicBatch {
    type Source = JobRef;
    type Output = MessageOutput;
    async fn open_results(
        &self,
        job: JobRef,
        limits: ResultLimits,
    ) -> Result<BatchDelivery<MessageOutput>> {
        self.results_stream(&job, limits)
            .await
            .map(BatchDelivery::Items)
    }
}
