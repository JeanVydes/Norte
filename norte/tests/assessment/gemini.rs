//! Gemini Decision wire coordinates native filtering separately from individual outcomes.
#![cfg(not(target_arch = "wasm32"))]
use super::support;
use norte_core::{
    Error, MediaKind, MediaPart, MediaSource, MimeType, Result,
    decision::{
        DecisionAnswer, DecisionModel, DecisionOutcome, DecisionRequest, Evidence, Question,
        QuestionKind,
    },
};
use norte_gemini::decision::GeminiDecision;
use norte_http::Endpoint;
use norte_testing::files_server::{Answer, Server};
use serde_json::{Value, json};
#[allow(
    clippy::expect_used,
    reason = "the fixture uses a constant unique question name"
)]
fn req() -> DecisionRequest {
    DecisionRequest::new(Evidence::text("Audio sample"))
        .with_question(
            "clear",
            Question::new(
                "Is it speech?",
                QuestionKind::Predicate {
                    positive: Some("spoken".into()),
                    negative: None,
                },
            ),
        )
        .expect("unique question name")
}
#[tokio::test]
async fn native_media_confidence_and_prompt_block_are_not_invented_per_question() -> Result<()> {
    let s = Server::start(vec![
        Answer::json(
            r#"{"answers":{"clear":{"type":"noul","noul":0.24,"confidence":0.76}},"usage":{"total_input_tokens":27,"total_output_tokens":0,"input_tokens_by_modality":[{"modality":"audio","tokens":15}]}}"#,
        ),
        Answer::json(
            r#"{"prompt_feedback":{"block_reason":"SAFETY","block_reason_message":"Input not evaluated"}}"#,
        ),
        Answer::json(
            r#"{"answers":{"clear":{"type":"noul","noul":0.1,"confidence":0.9}},"prompt_feedback":{"block_reason":"SAFETY"}}"#,
        ),
    ]);
    let a = GeminiDecision::new(support::bind_wire(
        &s,
        Endpoint::Decision,
        "v1beta/decisions",
        8192,
        norte_gemini::WIRE_DECISIONS,
    )?)?;
    let r = req().with_media([MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("audio/wav")?,
    )]);
    let res = a.decide(r).await?;
    assert!(res.model.is_none());
    let DecisionOutcome::Answers(answers) = res.outcome else {
        panic!("expected answers")
    };
    assert!(
        matches!(answers["clear"],DecisionAnswer::Predicate{probability,confidence:Some(c)} if probability.to_bits()==0.24_f64.to_bits()&&c.to_bits()==0.76_f64.to_bits())
    );
    assert_eq!(res.usage.expect("usage").input_tokens, Some(27));
    assert!(
        matches!(a.decide(req()).await?.outcome,DecisionOutcome::Blocked{reason,..} if reason=="SAFETY")
    );
    assert!(matches!(a.decide(req()).await, Err(Error::Codec(_))));
    let recorded = s.recorded();
    let sent = &recorded[0];
    let body: Value = serde_json::from_slice(&sent.body)?;
    assert_eq!(sent.path(), "/v1beta/decisions");
    assert_eq!(body["model"], "models/user-model");
    assert_eq!(
        body["input"][1],
        json!({"type":"audio","mime_type":"audio/wav","data":"AQID"})
    );
    assert_eq!(
        body["questions"]["clear"]["criteria"],
        json!({"true_description":"spoken"})
    );
    Ok(())
}
