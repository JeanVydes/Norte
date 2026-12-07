//! The blocking form of a stream: collect it into one assistant message.

use super::{
    BTreeMap, Error, FinishReason, GenerationId, Message, MessageOrigin, MessageStatus,
    ModelRequest, Result, StreamEvent, StreamExt, fold::StreamAccumulator,
};

/// The blocking form of the only primitive: collect a model stream into one
/// assistant message.
///
/// # Errors
///
/// Propagates model stream errors and any codec error from the accumulator.
/// Returns a codec error if the stream ends without a [`StreamEvent::Finish`].
pub async fn collect(model: &dyn crate::model::Model, request: ModelRequest) -> Result<Message> {
    let limits = request.limits;
    let mut stream = model.stream(request).await?;
    let mut accumulator = StreamAccumulator::new(limits);
    let mut continuity: BTreeMap<u32, crate::domain::continuity::ContinuityToken> = BTreeMap::new();
    while let Some(event) = stream.next().await {
        let event = event?;
        if let StreamEvent::Continuity { index, fragment } = &event {
            let merged = model
                .continuity()
                .merge(continuity.get(index).cloned(), fragment.clone())?;
            continuity.insert(*index, merged.clone());
            accumulator.attach_continuity(*index, merged)?;
            continue;
        }
        accumulator.apply(event)?;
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
