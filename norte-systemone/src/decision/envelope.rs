//! Native response metadata. Extra usage fields are retained as provider-owned metadata.
use super::answers::Answer;
use norte_core::{
    Result,
    decision::{DecisionOutcome, DecisionRequest, DecisionResponse, correlation::typed},
};
use serde::Deserialize;
use std::collections::BTreeMap;
#[derive(Deserialize)]
pub(super) struct Envelope {
    model: String,
    #[serde(deserialize_with = "norte_core::wire::unique::map")]
    answers: BTreeMap<String, Answer>,
    usage: Option<crate::assessment_usage::Counts>,
}

impl Envelope {
    pub(super) fn finish(self, r: &DecisionRequest) -> Result<DecisionResponse> {
        let outcome =
            DecisionOutcome::Answers(typed(self.answers, r.questions(), Answer::resolve)?);
        Ok(DecisionResponse {
            outcome,
            model: Some(self.model),
            id: None,
            usage: self.usage.map(Into::into),
        })
    }
}
