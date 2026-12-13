//! The native chat moderation wire sends message arrays; classification wraps each conversation.
#![cfg(not(target_arch = "wasm32"))]
use super::support;
use norte_core::{
    MediaKind, MediaPart, MediaSource, Message, MimeType, Part, Result, Role,
    classification::{ClassificationInput, Classifier},
    moderation::{ModerationInput, Moderator},
};
use norte_http::Endpoint;
use norte_mistral::{classification::MistralClassifier, moderation::ChatModerator};
use norte_testing::files_server::{Answer, Server};
use serde_json::{Value, json};

#[tokio::test]
async fn distinct_chat_envelopes_preserve_roles_and_visual_evidence() -> Result<()> {
    let s = Server::start(vec![
        Answer::json(r#"{"id":"c","model":"m","results":[{"shape":{"scores":{"round":0.7}}}]}"#),
        Answer::json(
            r#"{"id":"m","model":"m","results":[{"categories":{"class":false},"category_scores":{"class":0.2}}]}"#,
        ),
    ]);
    let chats = vec![vec![
        Message::system("Assess the example"),
        Message::new(
            Role::User,
            vec![Part::Media(MediaPart::new(
                MediaKind::Image,
                MediaSource::Url("https://media.example/box".into()),
                MimeType::new("image/png")?,
            ))],
        ),
    ]];
    let c = MistralClassifier::new(support::bind_wire(
        &s,
        Endpoint::ChatClassification,
        "chat/classifications",
        2048,
        norte_mistral::WIRE_CLASSIFICATION,
    )?)?;
    c.classify(ClassificationInput::Chats(&chats)).await?;
    let m = ChatModerator::new(support::bind_wire(
        &s,
        Endpoint::ChatModeration,
        "chat/moderations",
        2048,
        norte_mistral::WIRE_MODERATION,
    )?)?;
    m.moderate(ModerationInput::Chats(chats)).await?;
    let recorded = s.recorded();
    let first: Value = serde_json::from_slice(&recorded[0].body)?;
    let second: Value = serde_json::from_slice(&recorded[1].body)?;
    assert_eq!(recorded[0].path(), "/chat/classifications");
    assert_eq!(recorded[1].path(), "/chat/moderations");
    assert_eq!(first["input"][0]["messages"], second["input"][0]);
    assert_eq!(
        second["input"][0][1]["content"],
        json!([{"type":"image_url","image_url":"https://media.example/box"}])
    );
    Ok(())
}

#[tokio::test]
async fn image_and_sample_policies_reject_before_an_http_request() -> Result<()> {
    use norte_core::{Error, moderation::ModerationPart};
    use norte_openai::moderation::OpenAiModerator;
    let s = Server::start(vec![]);
    let moderator = OpenAiModerator::new(support::bind_wire(
        &s,
        Endpoint::Moderation,
        "moderate",
        256,
        norte_openai::WIRE_MODERATION,
    )?)?;
    let classifier = MistralClassifier::new(support::bind_wire(
        &s,
        Endpoint::Classification,
        "classify",
        256,
        norte_mistral::WIRE_CLASSIFICATION,
    )?)?;
    assert!(matches!(
        moderator.moderate(ModerationInput::Texts(vec![])).await,
        Err(Error::InvalidInput(_))
    ));
    assert!(matches!(
        classifier.classify(ClassificationInput::Texts(&[])).await,
        Err(Error::InvalidInput(_))
    ));
    for (kind, mime, source) in [
        (MediaKind::Audio, "image/png", MediaSource::Inline(vec![1])),
        (MediaKind::Image, "text/plain", MediaSource::Inline(vec![1])),
        (
            MediaKind::Image,
            "image/png",
            MediaSource::Url("https://name:secret@example.test/x".into()),
        ),
        (
            MediaKind::Image,
            "image/png",
            MediaSource::Url("file:///not-an-http-reference".into()),
        ),
    ] {
        let part = MediaPart::new(kind, source, MimeType::new(mime)?);
        let req = ModerationInput::Multimodal(vec![ModerationPart::Image(Box::new(part))]);
        assert!(matches!(
            moderator.moderate(req).await,
            Err(Error::InvalidInput(_))
        ));
    }
    let blob = MediaPart::new(
        MediaKind::Image,
        MediaSource::Blob(norte_core::BlobId::of(b"x")),
        MimeType::new("image/png")?,
    );
    assert!(matches!(
        moderator
            .moderate(ModerationInput::Multimodal(vec![ModerationPart::Image(
                Box::new(blob)
            )]))
            .await,
        Err(Error::Unsupported { .. })
    ));
    assert!(s.recorded().is_empty());
    Ok(())
}

#[test]
fn reference_encoder_budgets_the_complete_url_not_just_the_raw_bytes() -> Result<()> {
    use norte_core::{Error, domain::media::UrlSource};
    let s = Server::start(vec![]);
    let mime = MimeType::new("application/octet-stream")?;
    let expected = "data:application/octet-stream;base64,AQID";
    let binding = |limit| support::bind(&s, Endpoint::Classification, "x", limit);
    assert_eq!(
        binding(expected.len())?.reference_url(UrlSource::Inline(&mime, &[1, 2, 3]), 0)?,
        expected
    );
    assert!(matches!(
        binding(expected.len() - 1)?.reference_url(UrlSource::Inline(&mime, &[1, 2, 3]), 0),
        Err(Error::LimitExceeded { .. })
    ));
    assert!(matches!(
        binding(expected.len())?.reference_url(
            UrlSource::Remote("https://example.test/x"),
            expected.len() - 1
        ),
        Err(Error::LimitExceeded { .. })
    ));
    assert_eq!(
        norte_core::assessment::text_sample_bytes(&[String::new(), "é".to_owned()])?,
        4
    );
    Ok(())
}
