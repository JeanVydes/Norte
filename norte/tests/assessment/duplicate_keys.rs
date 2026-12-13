//! Named-map Decision wires must reject duplicate names before answer correlation.
use super::support;
use norte_core::{
    Error, Result,
    decision::{
        ChoiceValue, DecisionModel, DecisionOutcome, DecisionRequest, Evidence, Level, Question,
        QuestionKind,
    },
};
use norte_gemini::decision::GeminiDecision;
use norte_http::Endpoint;
use norte_systemone::decision::SystemOneDecision;
use norte_testing::files_server::{Answer, Server};

const VALID: &str = r#"{"model":"host-selected","answers":{
    "pick":{"type":"choice","choice":"yes","probabilities":{"yes":0.8,"no":0.2},"confidence":0.8},
    "grade":{"type":"score","score":0.75,"legend":{"0":"low","1":"high"},"probabilities":{"0":0.25,"1":0.75},"confidence":0.8}
}}"#;

// Each earlier value is otherwise valid. A decoder that keeps only the last key would
// therefore turn every ambiguous fixture back into a legitimate, correlated answer.
const DUPLICATES: &[(&str, &str)] = &[
    (
        r#""pick":{"type":"choice""#,
        r#""\u0070ick":{"type":"noul","noul":0.5,"confidence":0.5},"pick":{"type":"choice""#,
    ),
    (r#""yes":0.8"#, r#""\u0079es":0.1,"yes":0.8"#),
    (r#""0":"low""#, r#""0":"other","0":"low""#),
    (r#""0":0.25"#, r#""0":0.5,"0":0.25"#),
];

#[allow(
    clippy::expect_used,
    reason = "the fixture uses two constant unique question names"
)]
fn request() -> DecisionRequest {
    let choices = ["yes", "no"]
        .into_iter()
        .map(|s| (ChoiceValue::Text(s.into()), None))
        .collect();
    DecisionRequest::new(Evidence::text("package"))
        .with_question(
            "pick",
            Question::new("Assess", QuestionKind::Choice(choices)),
        )
        .and_then(|request| {
            request.with_question(
                "grade",
                Question::score("Assess", [Level::new("low"), Level::new("high")]),
            )
        })
        .expect("unique question names")
}

#[tokio::test]
async fn named_maps_reject_repeated_question_names_labels_and_level_indices() -> Result<()> {
    let responses = || {
        std::iter::once(Answer::json(VALID)).chain(DUPLICATES.iter().map(|(key, repeated)| {
            assert_eq!(VALID.matches(key).count(), 1);
            Answer::json(&VALID.replacen(key, repeated, 1))
        }))
    };
    let server = Server::start(responses().chain(responses()).collect());
    let gemini = GeminiDecision::new(support::bind_wire(
        &server,
        Endpoint::Decision,
        "decisions",
        4096,
        norte_gemini::WIRE_DECISIONS,
    )?)?;
    let systemone = SystemOneDecision::new(
        support::bind_wire(
            &server,
            Endpoint::Decision,
            "systemone",
            4096,
            norte_systemone::WIRE_DECISIONS,
        )?,
        support::decision_limits(),
    )?;
    for model in [&gemini as &dyn DecisionModel, &systemone] {
        assert!(
            matches!(model.decide(request()).await?.outcome, DecisionOutcome::Answers(answers) if answers.len() == 2)
        );
        for (key, _) in DUPLICATES {
            assert!(
                matches!(model.decide(request()).await, Err(Error::Codec(message)) if message.contains("duplicate")),
                "accepted or misclassified duplicate at {key}"
            );
        }
    }
    Ok(())
}
