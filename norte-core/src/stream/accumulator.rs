//! The blocking form of a stream: collect it into one assistant message.

use super::{
    Error, FinishReason, GenerationId, Message, MessageOrigin, MessageStatus, ModelRequest, Result,
    StreamExt, fold::StreamAccumulator,
};

/// The blocking form of the only primitive: collect a model stream into one
/// assistant message.
///
/// # Errors
///
/// Propagates model stream errors and any codec error from the accumulator.
/// Returns a codec error if the stream ends without a [`crate::StreamEvent::Finish`].
pub async fn collect(model: &dyn crate::model::Model, request: ModelRequest) -> Result<Message> {
    let limits = request.limits;
    let mut stream = model.stream(request).await?;
    let mut accumulator = StreamAccumulator::new(limits);
    while let Some(event) = stream.next().await {
        match event? {
            crate::StreamEvent::Continuity { index, fragment } => {
                accumulator.merge_continuity(index, fragment, model.continuity())?;
            }
            other => {
                accumulator.apply(other)?;
            }
        }
    }
    let accumulated = accumulator.finish()?;
    let finish_reason = accumulated
        .finish_reason
        .ok_or_else(|| Error::Codec("model stream ended without a Finish event".to_owned()))?;
    let status = match finish_reason {
        FinishReason::Length => MessageStatus::Truncated,
        FinishReason::Cancelled => MessageStatus::Interrupted,
        FinishReason::Stop
        | FinishReason::ToolCalls
        | FinishReason::ContentFilter
        | FinishReason::Refusal
        | FinishReason::Other(_) => MessageStatus::Complete,
    };
    Ok(
        Message::new(crate::domain::role::Role::Assistant, accumulated.parts).with_origin(
            MessageOrigin {
                model: model.reference().clone(),
                generation: GenerationId::new(),
                finish_reason,
                usage: accumulated.usage,
                status,
                request_digest: None,
            },
        ),
    )
}
