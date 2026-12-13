//! Reuse the native System One decision wire with System One or SubQ Snap.
//!
//! ```sh
//! SYSTEMONE_API_KEY=... SYSTEMONE_MODEL=... cargo run --manifest-path examples/cookbook/Cargo.toml --example decisions
//! SUBQ_API_KEY=... SUBQ_MODEL=... DECISION_SERVICE=subq cargo run --manifest-path examples/cookbook/Cargo.toml --example decisions
//! ```

use std::error::Error;

use norte::decision::{
    ChoiceValue, DecisionAnswer, DecisionModel, DecisionOutcome, DecisionRequest, Evidence, Level,
    Question,
};
use norte::http::ported::binding::JsonBinding;
use norte::http::{AuthScheme, Endpoint, ServiceBinding, VendorProfile};
use norte::systemone::decision::{DecisionLimits, SystemOneDecision};
use norte::{ModelId, ModelRef, ProviderId};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let subq = std::env::var("DECISION_SERVICE").is_ok_and(|value| value == "subq");
    let (provider, base, key, model) = if subq {
        (
            "subq",
            "https://api.subq.ai/v1",
            "SUBQ_API_KEY",
            std::env::var("SUBQ_MODEL")?,
        )
    } else {
        (
            "systemone",
            "https://system-one.dev/v1",
            "SYSTEMONE_API_KEY",
            std::env::var("SYSTEMONE_MODEL")?,
        )
    };
    let reference = ModelRef::new(ProviderId::new(provider)?, ModelId::new(model)?);
    let profile = VendorProfile::builder()
        .provider(reference.provider.clone())
        .wire("systemone.decisions")
        .base_url(base)
        .endpoint(Endpoint::Decision, "systemone")
        .auth(AuthScheme::bearer(std::env::var(key)?))
        .build()?;
    let binding = ServiceBinding::builder(profile)
        .build()?
        .bind_reference(reference)?;
    let byte_limit = std::num::NonZeroUsize::new(256 * 1024).ok_or("non-zero byte limit")?;
    let model = SystemOneDecision::new(
        JsonBinding::new(binding, byte_limit),
        DecisionLimits {
            questions: 8,
            name_chars: 64,
            choices: 2..=8,
            levels: 5,
            images: None,
            strict_names: true,
        },
    )?;
    let request = DecisionRequest::new(Evidence::text(
        "The item arrived sealed, undamaged, and one day after the promised date.",
    ))
    .with_question("damaged", Question::predicate("Is the package damaged?"))?
    .with_question(
        "action",
        Question::choice(
            "Choose the appropriate service action.",
            ["refund", "replace", "no-action"].map(ChoiceValue::text),
        ),
    )?
    .with_question(
        "severity",
        Question::score(
            "Score delivery impact from low to high.",
            ["low", "moderate", "high"].map(Level::new),
        ),
    )?;

    match model.decide(request).await?.outcome {
        DecisionOutcome::Blocked { reason, message } => {
            println!("provider blocked the evidence ({reason}): {message:?}");
        }
        DecisionOutcome::Answers(answers) => {
            for (name, answer) in answers {
                match answer {
                    DecisionAnswer::Predicate {
                        probability,
                        confidence,
                    } => println!("{name}: probability={probability} confidence={confidence:?}"),
                    DecisionAnswer::Choice {
                        selected,
                        probabilities,
                        confidence,
                    } => println!(
                        "{name}: selected={selected:?} distribution={probabilities:?} confidence={confidence}"
                    ),
                    DecisionAnswer::Score {
                        position,
                        levels,
                        confidence,
                    } => println!(
                        "{name}: position={position} levels={levels:?} confidence={confidence}"
                    ),
                    DecisionAnswer::Refusal => println!("{name}: refused"),
                }
            }
        }
    }
    Ok(())
}
