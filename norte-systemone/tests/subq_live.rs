//! Opt-in live probes for `SubQ`'s documented native Decisions wire.
//!
//! Run with `cargo test -p norte-systemone --test subq_live -- --ignored --nocapture`.
//! Tests use synthetic decision tasks and create no stored resource.

use std::{collections::BTreeMap, env, error::Error, num::NonZeroUsize, sync::Arc};

use norte_core::{
    ModelId, ModelRef, ProviderId,
    decision::{
        ChoiceValue, DecisionAnswer, DecisionModel, DecisionOutcome, DecisionRequest, Evidence,
        Level, Question, QuestionKind,
    },
};
use norte_http::{HttpClient, ported::binding::JsonBinding};
use norte_systemone::{
    decision::{DecisionLimits, SystemOneDecision},
    presets::subq_preset,
};

fn subq_key() -> Result<String, Box<dyn Error>> {
    env::var("SUBQ_API_KEY")
        .ok()
        .filter(|key| !key.is_empty())
        .ok_or_else(|| "SUBQ_API_KEY is required for live SubQ tests".into())
}

#[tokio::test]
#[ignore = "authorized live SubQ request; consumes provider quota"]
async fn subq_decision_preserves_choice_identity_and_reported_probabilities()
-> Result<(), Box<dyn Error>> {
    let preset = subq_preset()?;
    let profile = preset.profile_with_key(subq_key()?)?;
    let reference = ModelRef::new(ProviderId::new("subq")?, ModelId::new("subq-snap-1.3")?);
    let binding = JsonBinding::new(
        reference,
        profile,
        Arc::new(HttpClient::new()?),
        NonZeroUsize::new(1_000_000).ok_or("invalid body bound")?,
    )?;
    let model = SystemOneDecision::new(
        binding,
        DecisionLimits {
            questions: 256,
            name_chars: 100,
            choices: 2..=2_500,
            levels: 10,
            images: None,
            strict_names: true,
        },
    )?;
    let choices = BTreeMap::from([
        (
            ChoiceValue::Text("blue".to_owned()),
            Some("The color is blue".to_owned()),
        ),
        (
            ChoiceValue::Text("red".to_owned()),
            Some("The color is red".to_owned()),
        ),
    ]);
    let response = model
        .decide(DecisionRequest {
            state: Evidence::Text("The recorded color is BLUE.".to_owned()),
            media: Vec::new(),
            questions: BTreeMap::from([(
                "color".to_owned(),
                Question {
                    instructions: "Choose the matching color.".to_owned(),
                    kind: QuestionKind::Choice(choices),
                },
            )]),
        })
        .await?;
    let DecisionOutcome::Answers(answers) = response.outcome else {
        return Err("SubQ Decisions blocked the synthetic choice request".into());
    };
    let Some(DecisionAnswer::Choice {
        selected: ChoiceValue::Text(selected),
        probabilities,
        confidence,
    }) = answers.get("color")
    else {
        return Err("SubQ Decisions did not return the named choice answer".into());
    };
    if selected != "blue"
        || !probabilities.contains_key(&ChoiceValue::Text("blue".to_owned()))
        || !probabilities.contains_key(&ChoiceValue::Text("red".to_owned()))
    {
        return Err("SubQ Decisions did not preserve choice identity and distribution".into());
    }
    println!(
        "classification=VERIFIED wire=systemone.decisions model=subq-snap-1.3 answer=blue confidence={confidence} input_tokens={:?} output_tokens={:?}",
        response.usage.as_ref().and_then(|usage| usage.input_tokens),
        response
            .usage
            .as_ref()
            .and_then(|usage| usage.output_tokens),
    );
    Ok(())
}

#[tokio::test]
#[ignore = "authorized live SubQ request; consumes provider quota"]
#[allow(
    clippy::too_many_lines,
    reason = "the conformance case validates three correlated answer kinds in one provider response"
)]
async fn subq_decision_handles_predicate_score_and_multiple_named_questions()
-> Result<(), Box<dyn Error>> {
    let preset = subq_preset()?;
    let profile = preset.profile_with_key(subq_key()?)?;
    let reference = ModelRef::new(ProviderId::new("subq")?, ModelId::new("subq-snap-1.3")?);
    let binding = JsonBinding::new(
        reference,
        profile,
        Arc::new(HttpClient::new()?),
        NonZeroUsize::new(1_000_000).ok_or("invalid body bound")?,
    )?;
    let model = SystemOneDecision::new(
        binding,
        DecisionLimits {
            questions: 256,
            name_chars: 100,
            choices: 2..=2_500,
            levels: 10,
            images: None,
            strict_names: true,
        },
    )?;

    let response = model
        .decide(DecisionRequest {
            state: Evidence::Text(
                "Synthetic inventory card: active=true; units=12; restock_threshold=5.".to_owned(),
            ),
            media: Vec::new(),
            questions: BTreeMap::from([
                (
                    "active".to_owned(),
                    Question {
                        instructions: "Is the item marked active?".to_owned(),
                        kind: QuestionKind::Predicate {
                            positive: Some("The card says active=true.".to_owned()),
                            negative: Some("The card says active=false.".to_owned()),
                        },
                    },
                ),
                (
                    "stock_level".to_owned(),
                    Question {
                        instructions:
                            "Use this rubric: low=0–4 units, adequate=5–10 units, high=11+ units."
                                .to_owned(),
                        kind: QuestionKind::Score(vec![
                            Level {
                                label: "low".to_owned(),
                                description: None,
                            },
                            Level {
                                label: "adequate".to_owned(),
                                description: None,
                            },
                            Level {
                                label: "high".to_owned(),
                                description: None,
                            },
                        ]),
                    },
                ),
                (
                    "above_threshold".to_owned(),
                    Question {
                        instructions: "Are units strictly greater than the restock threshold?"
                            .to_owned(),
                        kind: QuestionKind::Predicate {
                            positive: Some("Units are greater than the threshold.".to_owned()),
                            negative: Some(
                                "Units are less than or equal to the threshold.".to_owned(),
                            ),
                        },
                    },
                ),
            ]),
        })
        .await?;

    let DecisionOutcome::Answers(answers) = response.outcome else {
        return Err("SubQ Decisions blocked the synthetic multi-question request".into());
    };
    if answers.len() != 3 {
        return Err("SubQ Decisions omitted a named synthetic question".into());
    }
    let Some(DecisionAnswer::Predicate {
        probability: active_probability,
        confidence: active_confidence,
    }) = answers.get("active")
    else {
        return Err("SubQ Decisions did not correlate the predicate answer".into());
    };
    let Some(DecisionAnswer::Score {
        position,
        levels,
        confidence: score_confidence,
    }) = answers.get("stock_level")
    else {
        return Err("SubQ Decisions did not correlate the score answer".into());
    };
    let Some(DecisionAnswer::Predicate {
        probability: threshold_probability,
        confidence: threshold_confidence,
    }) = answers.get("above_threshold")
    else {
        return Err("SubQ Decisions did not correlate the second predicate answer".into());
    };
    if !(0.0..=1.0).contains(active_probability)
        || !(0.0..=1.0).contains(threshold_probability)
        || *active_probability < 0.5
        || *threshold_probability < 0.5
        || !(1.0..=2.0).contains(position)
        || levels.len() != 3
        || levels
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>()
            != ["low", "adequate", "high"]
        || levels
            .iter()
            .any(|(_, probability)| !(0.0..=1.0).contains(probability))
    {
        return Err("SubQ Decisions returned an invalid predicate or score distribution".into());
    }
    println!(
        "classification=VERIFIED wire=systemone.decisions model=subq-snap-1.3 questions={} predicate_probabilities=2 score_levels={} score_position={position} confidences_reported={:?} input_tokens={:?} output_tokens={:?}",
        answers.len(),
        levels.len(),
        [
            active_confidence.is_some(),
            score_confidence.is_finite(),
            threshold_confidence.is_some()
        ],
        response.usage.as_ref().and_then(|usage| usage.input_tokens),
        response
            .usage
            .as_ref()
            .and_then(|usage| usage.output_tokens),
    );
    Ok(())
}
