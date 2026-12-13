//! Native response metadata. Extra usage fields are retained as provider-owned metadata.
use super::answers::Answer;
use norte_core::{
    Error, Result,
    decision::{DecisionOutcome, DecisionRequest, DecisionResponse, correlation::typed},
};
use serde::Deserialize;
use std::collections::BTreeMap;
#[derive(Deserialize)]
pub(super) struct Envelope {
    model: Option<String>,
    id: Option<String>,
    #[serde(default, deserialize_with = "norte_core::wire::unique::optional")]
    answers: Option<BTreeMap<String, Answer>>,
    prompt_feedback: Option<Feedback>,
    usage: Option<crate::assessment_usage::Counts>,
}
#[derive(Deserialize)]
struct Feedback {
    block_reason: Option<String>,
    block_reason_message: Option<String>,
}
impl Envelope {
    pub(super) fn finish(self, r: &DecisionRequest) -> Result<DecisionResponse> {
        let outcome = if let Some((reason, message)) = self
            .prompt_feedback
            .and_then(|f| f.block_reason.map(|r| (r, f.block_reason_message)))
        {
            if self.answers.as_ref().is_some_and(|a| !a.is_empty()) {
                return Err(Error::Codec(
                    "blocked decision response contains answers".into(),
                ));
            }
            DecisionOutcome::Blocked { reason, message }
        } else {
            DecisionOutcome::Answers(typed(
                self.answers
                    .ok_or_else(|| Error::Codec("missing decision answers".into()))?,
                r.questions(),
                Answer::resolve,
            )?)
        };
        Ok(DecisionResponse {
            outcome,
            model: self.model,
            id: self.id,
            usage: self.usage.map(Into::into),
        })
    }
}
