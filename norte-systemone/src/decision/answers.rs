//! Native answer union. Keys of distributions are user choices or numeric level indices.
use norte_core::{
    Result,
    decision::{
        DecisionAnswer, QuestionKind,
        correlation::{self, Probability, bad},
    },
};
use serde::Deserialize;
use std::collections::BTreeMap;
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(super) enum Answer {
    Noul {
        noul: Probability,
        confidence: Option<Probability>,
    },
    Choice {
        choice: String,
        #[serde(deserialize_with = "norte_core::wire::unique::map")]
        probabilities: BTreeMap<String, Probability>,
        confidence: Probability,
    },
    Score {
        score: f64,
        #[serde(deserialize_with = "norte_core::wire::unique::map")]
        probabilities: BTreeMap<String, Probability>,
        #[serde(deserialize_with = "norte_core::wire::unique::map")]
        legend: BTreeMap<String, String>,
        confidence: Probability,
    },
}
impl Answer {
    pub(super) fn resolve(self, expected: &QuestionKind) -> Result<DecisionAnswer> {
        match (self, expected) {
            (Self::Noul { noul, confidence }, QuestionKind::Predicate { .. }) => {
                Ok(DecisionAnswer::Predicate {
                    probability: noul.into(),
                    confidence: confidence.map(Into::into),
                })
            }
            (
                Self::Choice {
                    choice,
                    probabilities,
                    confidence,
                },
                QuestionKind::Choice(options),
            ) => correlation::text_choice(choice, probabilities, confidence, options),
            (
                Self::Score {
                    score,
                    probabilities,
                    legend,
                    confidence,
                },
                QuestionKind::Score(expected),
            ) => {
                let levels =
                    correlation::indexed_levels(legend, probabilities, expected.len(), |i| {
                        i.to_string()
                    })?;
                correlation::score(score, levels, confidence.into(), expected)
            }
            _ => Err(bad()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_null_predicate_confidence_remain_unreported() -> Result<()> {
        let expected = QuestionKind::Predicate {
            positive: None,
            negative: None,
        };
        for input in [
            r#"{"type":"noul","noul":0.4}"#,
            r#"{"type":"noul","noul":0.4,"confidence":null}"#,
        ] {
            let answer: Answer = serde_json::from_str(input)?;
            assert!(matches!(
                answer.resolve(&expected)?,
                DecisionAnswer::Predicate {
                    confidence: None,
                    ..
                }
            ));
        }
        Ok(())
    }
}
