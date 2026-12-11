//! The portable results port uses the scoped native Message Batches endpoint.
use super::AnthropicBatch;
use norte_core::{
    Message, Result,
    batch::{BatchDelivery, BatchResults, ResultLimits},
    operation::JobRef,
};

#[async_trait::async_trait]
impl BatchResults for AnthropicBatch {
    type Source = JobRef;
    type Output = Message;
    async fn open_results(
        &self,
        job: JobRef,
        limits: ResultLimits,
    ) -> Result<BatchDelivery<Message>> {
        self.results_stream(&job, limits)
            .await
            .map(|rows| BatchDelivery::Items(rows).try_map(|out| Ok(out.message)))
    }
}
