//! A consumer only knows the domain ports; configured service names do not select the wire.
#![cfg(not(target_arch = "wasm32"))]
use super::support;
use norte_core::{
    Result,
    decision::{
        DecisionAnswer, DecisionModel, DecisionOutcome, DecisionRequest, Evidence, Question,
        QuestionKind,
    },
    moderation::{ModerationInput, Moderator},
};
use norte_gemini::decision::GeminiDecision;
use norte_http::Endpoint;
use norte_openai::{decision::OpenAiDecision, moderation::OpenAiModerator};
use norte_systemone::decision::SystemOneDecision;
use norte_testing::files_server::{Answer, Server};
use std::collections::BTreeMap;

async fn inspect(model: &dyn DecisionModel) -> Result<()> {
    let outcome = model
        .decide(DecisionRequest {
            state: Evidence::Text("A rectangle".into()),
            media: Vec::new(),
            questions: BTreeMap::from([(
                "square".into(),
                Question {
                    instructions: "Does it have equal sides?".into(),
                    kind: QuestionKind::Predicate {
                        positive: None,
                        negative: None,
                    },
                },
            )]),
        })
        .await?
        .outcome;
    assert!(matches!(outcome, DecisionOutcome::Answers(ref answers)
        if matches!(answers.get("square"),Some(DecisionAnswer::Predicate{probability,..}) if probability.to_bits()==0.5_f64.to_bits())));
    Ok(())
}

#[tokio::test]
async fn three_decision_wires_use_one_unmodified_consumer() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(
            r#"{"model":"a","answers":[{"name":"square","type":"predicate","probability":0.5}]}"#,
        ),
        Answer::json(r#"{"answers":{"square":{"type":"noul","confidence":0.8,"noul":0.5}}}"#),
        Answer::json(r#"{"model":"c","answers":{"square":{"type":"noul","noul":0.5}}}"#),
    ]);
    let binding = |route| support::bind(&server, Endpoint::Decision, route, 2048);
    let models: Vec<Box<dyn DecisionModel>> = vec![
        Box::new(OpenAiDecision::new(binding("first")?)?),
        Box::new(GeminiDecision::new(binding("second")?)?),
        Box::new(SystemOneDecision::new(
            binding("third")?,
            super::support::decision_limits(),
        )?),
    ];
    for model in models {
        inspect(&*model).await?;
    }
    assert_eq!(
        server
            .recorded()
            .iter()
            .map(norte_testing::files_server::Recorded::path)
            .collect::<Vec<_>>(),
        ["/first", "/second", "/third"]
    );
    Ok(())
}

async fn verdict(model: &dyn Moderator) -> Result<Option<bool>> {
    let response = model
        .moderate(ModerationInput::Texts(vec!["hello".into()]))
        .await?;
    Ok(response
        .results
        .first()
        .ok_or_else(|| norte_core::Error::Codec("missing moderation row".into()))?
        .flagged)
}

#[tokio::test]
async fn one_moderation_consumer_preserves_absence_of_native_verdict() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(
            r#"{"id":"1","model":"a","results":[{"flagged":false,"categories":{},"category_scores":{}}]}"#,
        ),
        Answer::json(
            r#"{"id":"2","model":"b","results":[{"categories":{},"category_scores":{}}]}"#,
        ),
    ]);
    let binding = |route| support::bind(&server, Endpoint::Moderation, route, 2048);
    assert_eq!(
        verdict(&OpenAiModerator::new(binding("first")?)?).await?,
        Some(false)
    );
    assert_eq!(
        verdict(&OpenAiModerator::text_only(support::bind_profile(
            &server,
            Endpoint::Moderation,
            "second",
            2048,
            Some(norte_http::Quirk::ModerationCategoryVerdictsOnly)
        )?)?)
        .await?,
        None
    );
    Ok(())
}

#[tokio::test]
async fn one_system_one_codec_accepts_two_deployments_with_distinct_limits() -> Result<()> {
    use norte_core::ModelRef;
    use norte_http::{HttpClient, VendorProfile, ported::binding::JsonBinding};
    use norte_systemone::decision::DecisionLimits;
    use std::{num::NonZeroUsize, sync::Arc};
    for (provider, limits) in [
        (
            "hosted-fixture",
            DecisionLimits {
                questions: 32,
                name_chars: 100,
                choices: 2..=255,
                levels: 10,
                images: None,
                strict_names: true,
            },
        ),
        ("snap-fixture", support::decision_limits()),
    ] {
        let server = Server::start(vec![Answer::json(
            r#"{"model":"resolved","answers":{"square":{"type":"noul","noul":0.5}},"usage":{"input_tokens":120,"output_tokens":0}}"#,
        )]);
        let model = ModelRef::new(provider.parse()?, "host-selected".parse()?);
        let profile = VendorProfile::new(
            model.provider.clone(),
            "arbitrary-wire-label".parse()?,
            &server.base,
        )?
        .with_endpoint(Endpoint::Decision, "v1/systemone");
        let binding = JsonBinding::new(
            model,
            profile,
            Arc::new(HttpClient::new()?),
            NonZeroUsize::new(65536).expect("nonzero"),
        )?;
        inspect(&SystemOneDecision::new(binding, limits)?).await?;
        let calls = server.recorded();
        assert_eq!(calls[0].path(), "/v1/systemone");
        let message: serde_json::Value = serde_json::from_slice(&calls[0].body)?;
        assert_eq!(message["model"], "host-selected");
        assert_eq!(message["questions"]["square"]["type"], "noul");
        assert_eq!(message["state"], "A rectangle");
    }
    Ok(())
}
