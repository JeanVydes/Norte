//! Ordered native answer union; refusals carry no invented probability.
use norte_core::{
    Result,
    decision::{
        ChoiceValue, DecisionAnswer, DecisionOutcome, DecisionRequest, DecisionResponse,
        QuestionKind,
        correlation::{self, Probability, bad},
    },
};
use serde::Deserialize;
use std::collections::BTreeMap;
#[derive(Deserialize)]
pub(super) struct Envelope {
    model: String,
    id: Option<String>,
    answers: Vec<Named>,
    usage: Option<crate::assessment_usage::Counts>,
}
#[derive(Deserialize)]
struct Named {
    name: String,
    #[serde(flatten)]
    kind: Answer,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Answer {
    Refusal,
    Predicate {
        probability: Probability,
    },
    Choice {
        choice: ChoiceValue,
        probabilities: Vec<Alternative>,
        confidence: Probability,
    },
    Score {
        score: f64,
        probabilities: Vec<Band>,
        confidence: Probability,
    },
}
#[derive(Deserialize)]
struct Alternative {
    value: ChoiceValue,
    probability: Probability,
}
#[derive(Deserialize)]
struct Band {
    value: usize,
    label: String,
    probability: Probability,
}
impl Answer {
    fn resolve(self, q: &QuestionKind) -> Result<DecisionAnswer> {
        match (self, q) {
            (Self::Refusal, _) => Ok(DecisionAnswer::Refusal),
            (Self::Predicate { probability }, QuestionKind::Predicate { .. }) => {
                Ok(DecisionAnswer::Predicate {
                    probability: probability.into(),
                    confidence: None,
                })
            }
            (
                Self::Choice {
                    choice,
                    probabilities,
                    confidence,
                },
                QuestionKind::Choice(options),
            ) => {
                let mut values = BTreeMap::new();
                for row in probabilities {
                    if values.insert(row.value, row.probability.into()).is_some() {
                        return Err(bad());
                    }
                }
                correlation::choice(choice, values, confidence.into(), options)
            }
            (
                Self::Score {
                    score,
                    probabilities,
                    confidence,
                },
                QuestionKind::Score(expected),
            ) => {
                let mut values = BTreeMap::new();
                for row in probabilities {
                    if row.value >= expected.len()
                        || values
                            .insert(row.value, (row.label, row.probability.into()))
                            .is_some()
                    {
                        return Err(bad());
                    }
                }
                correlation::score(
                    score,
                    values.into_values().collect(),
                    confidence.into(),
                    expected,
                )
            }
            _ => Err(bad()),
        }
    }
}
impl Envelope {
    pub(super) fn finish(self, r: &DecisionRequest) -> Result<DecisionResponse> {
        let answers = correlation::typed(
            self.answers.into_iter().map(|a| (a.name, a.kind)),
            r.questions(),
            Answer::resolve,
        )?;
        Ok(DecisionResponse {
            id: self.id,
            model: Some(self.model),
            outcome: DecisionOutcome::Answers(answers),
            usage: self.usage.map(Into::into),
        })
    }
}
