use norte_core::{
    MediaKind, MediaPart, MediaSource, MimeType, Result,
    moderation::{ModerationInput, ModerationPart, Moderator},
};
use norte_http::Endpoint;
use norte_openai::moderation::OpenAiModerator;
use norte_testing::files_server::{Answer, Server};
use serde_json::Value;

use super::support;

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
    let a = OpenAiModerator::new(support::bind_wire(
        &s,
        Endpoint::Moderation,
        "moderations",
        2048,
        norte_openai::WIRE_MODERATION,
    )?)?;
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
    let m = OpenAiModerator::text_only(support::bind_profile_wire(
        &s,
        Endpoint::Moderation,
        "moderations",
        2048,
        Some(norte_http::Quirk::ModerationCategoryVerdictsOnly),
        norte_openai::WIRE_MODERATION,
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
