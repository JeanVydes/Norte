use super::*;
use norte_gemini::decision::GeminiDecision;
use norte_mistral::classification::MistralClassifier;
use norte_openai::moderation::OpenAiModerator;

#[test]
fn native_assessment_codecs_reject_foreign_wire_families_before_io() -> Result<()> {
    let server = Server::start(vec![]);
    let decision = |wire| support::bind_wire(&server, Endpoint::Decision, "decision", 2048, wire);
    let classification = |wire| {
        support::bind_wire(
            &server,
            Endpoint::Classification,
            "classification",
            2048,
            wire,
        )
    };
    let moderation =
        |endpoint, wire| support::bind_wire(&server, endpoint, "moderation", 2048, wire);

    assert!(OpenAiDecision::new(decision(norte_gemini::WIRE_DECISIONS)?).is_err());
    assert!(GeminiDecision::new(decision(norte_openai::WIRE_DECISIONS)?).is_err());
    assert!(
        SystemOneDecision::new(
            decision(norte_openai::WIRE_DECISIONS)?,
            super::super::support::decision_limits(),
        )
        .is_err()
    );
    assert!(MistralClassifier::new(classification(norte_mistral::WIRE_MODERATION)?).is_err());
    assert!(
        norte_mistral::moderation::ChatModerator::new(moderation(
            Endpoint::ChatModeration,
            norte_mistral::WIRE_CLASSIFICATION,
        )?)
        .is_err()
    );
    assert!(
        OpenAiModerator::new(moderation(
            Endpoint::Moderation,
            norte_openai::WIRE_DECISIONS,
        )?)
        .is_err()
    );
    assert!(server.recorded().is_empty());
    Ok(())
}
