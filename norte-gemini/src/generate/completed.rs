//! Projection of one completed Generate answer; reuse the streaming wire decoder
//! and core fold instead of maintaining a second table of parts, usage and stops.
use super::{GeminiGenerate, output::Generated, stream::Decoder};
use crate::continuity::GeminiContinuity;
use norte_core::{
    Error, FinishReason, GenerationId, Message, MessageOrigin, MessageStatus, ModelId, ModelRef,
    Result, Role, StreamAccumulator, StreamLimits,
};

impl GeminiGenerate {
    /// Convert one completed native generation to the same portable assistant
    /// message returned by the job-backed Batch reader. For an already acquired
    /// Gemini Files JSONL body, bind [`crate::batch::decode_record`] to
    /// [`norte_core::batch::JsonlResults`], then project the resulting
    /// [`norte_core::batch::BatchDelivery`] with this method.
    ///
    /// # Errors
    /// Rejects incomplete or ambiguous answers and an absent/invalid provider-reported
    /// model revision; the bound submission model is never substituted. Multiple
    /// candidates share response-wide usage and cannot be represented by independent
    /// message origins without double-counting. Keep the native [`Generated`] in that case.
    pub fn completed_message(&self, generated: Generated) -> Result<Message> {
        if generated.candidates.len() > 1 {
            return Err(Error::InvalidInput(
                "Gemini returned multiple candidates with response-wide usage; use native_results to retain them".into(),
            ));
        }
        let blocked = generated
            .prompt_feedback
            .as_ref()
            .and_then(|f| f.block_reason.as_deref())
            .is_some_and(|reason| !matches!(reason, "" | "BLOCK_REASON_UNSPECIFIED"));
        match generated.candidates.first() {
            None if !blocked => {
                return Err(Error::Codec(
                    "Gemini returned neither a candidate nor a blocked prompt".into(),
                ));
            }
            Some(_) if blocked => {
                return Err(Error::Codec(
                    "Gemini returned both a candidate and a blocked prompt".into(),
                ));
            }
            Some(candidate)
                if candidate
                    .content
                    .as_ref()
                    .and_then(|c| c.role.as_deref())
                    .is_some_and(|role| role != "model") =>
            {
                return Err(Error::Codec(
                    "completed Gemini candidate has a non-model role".into(),
                ));
            }
            _ => {}
        }
        let revision = generated.model_version.as_deref().ok_or_else(|| Error::Codec(
            "Gemini result lacks modelVersion for a neutral message origin; use native_results for wire data".into()
        ))?;
        let model = ModelRef::new(
            self.binding.reference().provider.clone(),
            ModelId::new(revision)?,
        );
        let wire = GeminiContinuity::new(self.continuity.family().clone(), model.clone());
        let mut decoder = Decoder::new(wire.clone(), self.binding.profile().quirks());
        let mut fold = StreamAccumulator::new(StreamLimits::default());
        for event in decoder.generated(generated)? {
            match event {
                norte_core::StreamEvent::Continuity { index, fragment } => {
                    fold.merge_continuity(index, fragment, &wire)?;
                }
                other => {
                    fold.apply(other)?;
                }
            }
        }
        let output = fold.finish()?;
        let finish = output.finish_reason.ok_or_else(|| {
            Error::Codec("completed Gemini response lacks a finish reason".into())
        })?;
        let status = match finish {
            FinishReason::Length => MessageStatus::Truncated,
            FinishReason::Cancelled => MessageStatus::Interrupted,
            _ => MessageStatus::Complete,
        };
        Ok(
            Message::new(Role::Assistant, output.parts).with_origin(MessageOrigin::new(
                model,
                GenerationId::new(),
                finish,
                output.usage,
                status,
            )),
        )
    }
}
