//! Local HTTP fixtures exercise public models; no live inference or keys.
#![cfg(not(target_arch = "wasm32"))]
use norte_core::{
    Error, MediaKind, MediaPart, MediaSource, MimeType, Result,
    classification::{ClassificationInput, Classifier},
    decision::{
        ChoiceValue, DecisionAnswer, DecisionModel, DecisionOutcome, DecisionRequest, Evidence,
        Level, Question, QuestionKind,
    },
    moderation::{ModerationInput, ModerationPart, Moderator},
};
use norte_http::Endpoint;
use norte_mistral::classification::MistralClassifier;
use norte_openai::{decision::OpenAiDecision, moderation::OpenAiModerator};
use norte_systemone::decision::SystemOneDecision;
use norte_testing::files_server::{Answer, Server};
use serde_json::{Value, json};
use std::collections::BTreeMap;

use super::support;
use support::bind;
fn question(kind: QuestionKind) -> Question {
    Question {
        instructions: "Assess the example".into(),
        kind,
    }
}
fn predicate() -> QuestionKind {
    QuestionKind::Predicate {
        positive: None,
        negative: None,
    }
}
fn request(kind: QuestionKind) -> DecisionRequest {
    DecisionRequest {
        state: Evidence::Text("A blue package".into()),
        media: Vec::new(),
        questions: BTreeMap::from([("tag".into(), question(kind))]),
    }
}
fn rubric() -> QuestionKind {
    QuestionKind::Score(
        ["little", "much"]
            .into_iter()
            .map(|s| Level {
                label: s.into(),
                description: None,
            })
            .collect(),
    )
}
#[tokio::test]
async fn snap_preserves_fractional_score_and_question_correlation() -> Result<()> {
    let reply = json!({"model":"resolved","answers":{"score":{"type":"score","score":0.75,"legend":{"0":"little","1":"much"},"probabilities":{"0":0.25,"1":0.75},"confidence":0.4},"tag":{"type":"noul","noul":0.31}},"usage":{"input_tokens":14,"output_tokens":0}});
    let s = Server::start(vec![Answer::json(&reply.to_string())]);
    let adapter = SystemOneDecision::new(
        bind(&s, Endpoint::Decision, "systemone", 4096)?,
        super::support::decision_limits(),
    )?;
    let mut r = request(predicate());
    r.questions.insert("score".into(), question(rubric()));
    r.state = Evidence::Structured(r#"{"color":"blue"}"#.into());
    r.media.push(MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("image/png")?,
    ));
    let result = adapter.decide(r).await?;
    let DecisionOutcome::Answers(answers) = result.outcome else {
        panic!("expected answers")
    };
    assert!(
        matches!(answers["tag"],DecisionAnswer::Predicate{probability:v,confidence:None} if v.to_bits()==0.31_f64.to_bits())
    );
    assert!(
        matches!(answers["score"],DecisionAnswer::Score{position,confidence,..} if position.to_bits()==0.75_f64.to_bits() && confidence.to_bits()==0.4_f64.to_bits())
    );
    assert_eq!(result.usage.expect("reported").output_tokens, Some(0));
    let sent = s.one();
    assert_eq!(sent.path(), "/systemone");
    let body: Value = serde_json::from_slice(&sent.body)?;
    assert_eq!(
        body["images"],
        json!([{"mediaType":"image/png","base64":"AQID"}])
    );
    assert_eq!(body["questions"]["tag"]["type"], "noul");
    assert_eq!(
        body["questions"]["score"]["criteria"],
        json!(["little", "much"])
    );
    assert_eq!(body["state"]["color"], "blue");
    Ok(())
}
#[tokio::test]
async fn openai_choice_distinguishes_boolean_from_string_and_exposes_refusal() -> Result<()> {
    let s = Server::start(vec![Answer::json(
        r#"{"model":"m","answers":[{"type":"refusal","name":"other"},{"type":"choice","name":"tag","choice":true,"probabilities":[{"value":"true","probability":0.1},{"value":true,"probability":0.9}],"confidence":0.75}],"usage":{"input_tokens":42,"input_tokens_details":{"cache_write_tokens":1,"cached_tokens":5},"output_tokens":3,"output_tokens_details":{"reasoning_tokens":2},"total_tokens":45}}"#,
    )]);
    let mut r = request(QuestionKind::Choice(BTreeMap::from([
        (ChoiceValue::Text("true".into()), None),
        (ChoiceValue::Boolean(true), Some("literal".into())),
    ])));
    r.questions.insert("other".into(), question(predicate()));
    let a = OpenAiDecision::new(bind(&s, Endpoint::Decision, "decisions", 4096)?)?;
    let res = a.decide(r).await?;
    let DecisionOutcome::Answers(answers) = res.outcome else {
        panic!("expected answers")
    };
    assert!(matches!(answers["other"], DecisionAnswer::Refusal));
    assert!(
        matches!(answers["tag"],DecisionAnswer::Choice{selected:ChoiceValue::Boolean(true),ref probabilities,..} if probabilities.len()==2)
    );
    let usage = res.usage.expect("reported");
    assert_eq!(
        (
            usage.input_tokens,
            usage.cache_read_tokens,
            usage.cache_write_tokens,
            usage.output_tokens,
            usage.reasoning_tokens,
        ),
        (Some(42), Some(5), Some(1), Some(3), Some(2))
    );
    assert_eq!(usage.vendor["total_tokens"], 45);
    let sent = s.one();
    let b: Value = serde_json::from_slice(&sent.body)?;
    assert_eq!(sent.path(), "/decisions");
    assert!(b["questions"].is_array());
    assert!(b.get("state").is_none());
    Ok(())
}
#[tokio::test]
async fn malformed_unmatched_and_repeated_answers_fail_instead_of_becoming_confident() -> Result<()>
{
    let cases = [
        r#"{"model":"m","answers":[]}"#,
        r#"{"model":"m","answers":[{"name":"unknown","type":"predicate","probability":0.5}]}"#,
        r#"{"model":"m","answers":[{"name":"tag","type":"predicate","probability":2}]}"#,
        r#"{"model":"m","answers":[{"name":"tag","type":"predicate","probability":1},{"name":"tag","type":"refusal"}]}"#,
        r#"{"model":"m","answers":[{"name":"tag","type":"choice","choice":"x"}]}"#,
    ];
    let s = Server::start(cases.iter().map(|x| Answer::json(x)).collect());
    let a = OpenAiDecision::new(bind(&s, Endpoint::Decision, "decisions", 4096)?)?;
    for _ in cases {
        assert!(matches!(
            a.decide(request(predicate())).await,
            Err(Error::Codec(_))
        ));
    }
    Ok(())
}
#[tokio::test]
async fn unsupported_decision_evidence_and_request_limits_do_not_issue_http() -> Result<()> {
    let s = Server::start(vec![]);
    let a = SystemOneDecision::new(
        bind(&s, Endpoint::Decision, "systemone", 90)?,
        super::support::decision_limits(),
    )?;
    let mut r = request(predicate());
    r.media.push(MediaPart::new(
        MediaKind::Image,
        MediaSource::Url("https://example.com/a".into()),
        MimeType::new("image/png")?,
    ));
    assert!(matches!(a.decide(r).await, Err(Error::Unsupported { .. })));
    assert!(matches!(
        a.decide(request(predicate())).await,
        Err(Error::LimitExceeded { .. })
    ));
    assert!(s.recorded().is_empty());
    Ok(())
}
#[tokio::test]
async fn classifier_preserves_independent_targets_and_uncalibrated_scores() -> Result<()> {
    let s = Server::start(vec![
        Answer::json(
            r#"{"id":"x","model":"m","results":[{"color":{"scores":{"blue":4,"green":-1}}},{"shape":{"scores":{"circle":0.05}}}],"usage":{"prompt_tokens":21,"request_count":1}}"#,
        ),
        Answer::json(r#"{"id":"x","model":"m","results":[]}"#),
        Answer::status("429 Too Many Requests"),
    ]);
    let a = MistralClassifier::new(bind(&s, Endpoint::Classification, "classifications", 1024)?)?;
    let text = vec!["blue".into(), "round".into()];
    let res = a.classify(ClassificationInput::Texts(&text)).await?;
    assert_eq!(
        res.results[0]["color"]["green"].to_bits(),
        (-1_f64).to_bits()
    );
    assert_eq!(res.usage.expect("usage").vendor["request_count"], 1);
    assert!(matches!(
        a.classify(ClassificationInput::Texts(&text)).await,
        Err(Error::Codec(_))
    ));
    assert!(matches!(
        a.classify(ClassificationInput::Texts(&text)).await,
        Err(Error::Provider(_))
    ));
    let sent = s.recorded();
    assert_eq!(sent[0].path(), "/classifications");
    assert_eq!(
        serde_json::from_slice::<Value>(&sent[0].body)?["input"],
        json!(text)
    );
    Ok(())
}
#[tokio::test]
async fn moderation_preserves_joint_evidence_and_does_not_fabricate_global_flags() -> Result<()> {
    let s = Server::start(vec![
        Answer::json(
            r#"{"id":"x","model":"m","results":[{"flagged":false,"categories":{"native/future":false},"category_scores":{"native/future":0.14},"category_applied_input_types":{"native/future":["image","text"]}}]}"#,
        ),
        Answer::json(
            r#"{"id":"y","model":"n","results":[{"categories":{"other":true},"category_scores":{"other":0.8}}]}"#,
        ),
    ]);
    let a = OpenAiModerator::new(bind(&s, Endpoint::Moderation, "moderations", 2048)?)?;
    let req = ModerationInput::Multimodal(vec![
        ModerationPart::Text("package".into()),
        ModerationPart::Image(Box::new(MediaPart::new(
            MediaKind::Image,
            MediaSource::Url("https://media.example/box".into()),
            MimeType::new("image/png")?,
        ))),
    ]);
    let out = a.moderate(req).await?;
    assert_eq!(out.results.len(), 1);
    assert_eq!(out.results[0].flagged, Some(false));
    assert_eq!(
        out.results[0].applied_input_types.as_ref().expect("types")["native/future"].len(),
        2
    );
    assert!(out.usage.is_none());
    let m = OpenAiModerator::text_only(support::bind_profile(
        &s,
        Endpoint::Moderation,
        "moderations",
        2048,
        Some(norte_http::Quirk::ModerationCategoryVerdictsOnly),
    )?)?;
    let out = m
        .moderate(ModerationInput::Texts(vec!["hello".into()]))
        .await?;
    assert_eq!(out.results[0].flagged, None);
    assert!(out.results[0].categories["other"]);
    let sent = s.recorded();
    let body: Value = serde_json::from_slice(&sent[0].body)?;
    assert_eq!(
        body["input"][1]["image_url"]["url"],
        "https://media.example/box"
    );
    Ok(())
}

#[tokio::test]
async fn duplicate_named_answer_and_untyped_token_counts_are_not_accepted() -> Result<()> {
    let server = Server::start(vec![
        Answer::json(
            r#"{"model":"m","answers":{"tag":{"type":"noul","noul":0.1},"tag":{"type":"noul","noul":0.9}}}"#,
        ),
        Answer::json(
            r#"{"model":"m","answers":{"tag":{"type":"noul","noul":0.5}},"usage":{"input_tokens":"many"}}"#,
        ),
    ]);
    let adapter = SystemOneDecision::new(
        bind(&server, Endpoint::Decision, "systemone", 4096)?,
        super::support::decision_limits(),
    )?;
    for _ in 0..2 {
        assert!(matches!(
            adapter.decide(request(predicate())).await,
            Err(Error::Codec(_))
        ));
    }
    Ok(())
}

#[tokio::test]
async fn structured_decision_evidence_preserves_original_decimal_precision() -> Result<()> {
    let server = Server::start(vec![Answer::json(
        r#"{"model":"m","answers":{"tag":{"type":"noul","noul":0.9}}}"#,
    )]);
    let adapter = SystemOneDecision::new(
        bind(&server, Endpoint::Decision, "systemone", 4096)?,
        super::support::decision_limits(),
    )?;
    let source = r#"{"ratio":1.000000000000000000000000000001}"#;
    let mut r = request(predicate());
    r.state = Evidence::Structured(source.into());
    adapter.decide(r).await?;
    assert!(
        std::str::from_utf8(&server.recorded()[0].body)
            .expect("UTF-8 wire")
            .contains(source)
    );
    Ok(())
}
