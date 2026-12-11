//! Opt-in live probes for `SubQ`'s documented native Decisions wire.
//!
//! Run with `cargo test -p norte-systemone --test subq_live -- --ignored --nocapture`.
//! This test uses a synthetic choice task and creates no stored resource.

use std::{collections::BTreeMap, error::Error, fs, num::NonZeroUsize, sync::Arc};

use norte_core::{
    ModelId, ModelRef, ProviderId,
    decision::{
        ChoiceValue, DecisionAnswer, DecisionModel, DecisionOutcome, DecisionRequest, Evidence,
        Question, QuestionKind,
    },
};
use norte_http::{HttpClient, ported::binding::JsonBinding};
use norte_systemone::{
    decision::{DecisionLimits, SystemOneDecision},
    presets::subq_preset,
};
use serde_json::Value;

fn subq_key() -> Result<String, Box<dyn Error>> {
    let secrets: Value =
        serde_json::from_slice(&fs::read("/home/jean/.config/norte-code/secrets.json")?)?;
    secrets
        .get("subq")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "SubQ credential is missing".into())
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
