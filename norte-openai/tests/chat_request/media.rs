//! One aspect of the mapping, with the cases that pin it.

use super::shared::*;
use norte_core::*;
use norte_http::Quirks;

#[test]
fn media_in_a_tool_result_is_a_typed_error() {
    let call_id = CallId::new();
    let result = ToolResultPart {
        call_id,
        parts: vec![
            Part::text("here is the chart"),
            Part::Media(MediaPart::new(
                MediaKind::Image,
                MediaSource::Inline(vec![1, 2, 3]),
                MimeType::new("image/png").expect("mime"),
            )),
        ],
        structured: None,
        is_error: false,
    };
    let request = ModelRequest::new(model().expect("model"), vec![Message::tool(vec![result])]);
    let error = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect_err("refused");
    assert!(
        matches!(error, Error::Capability { ref feature, .. } if feature.contains("tool result")),
        "unexpected error: {error}"
    );
}

#[test]
fn inline_image_becomes_an_image_url_block() {
    let media = MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("image/png").expect("mime"),
    );
    let message = Message::new(Role::User, vec![Part::text("look"), Part::Media(media)]);
    let request = ModelRequest::new(model().expect("model"), vec![message]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["content"][0]["type"], "text");
    let url = body["messages"][0]["content"][1]["image_url"]["url"]
        .as_str()
        .expect("url");
    assert!(url.starts_with("data:image/png;base64,"));
}

#[test]
fn inline_document_becomes_a_file_block() {
    let media = MediaPart::new(
        MediaKind::Document,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("application/pdf").expect("mime"),
    );
    let message = Message::new(Role::User, vec![Part::Media(media)]);
    let request = ModelRequest::new(model().expect("model"), vec![message]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["content"][0]["type"], "file");
    assert_eq!(
        body["messages"][0]["content"][0]["file"]["filename"],
        "upload.pdf"
    );
    let data = body["messages"][0]["content"][0]["file"]["file_data"]
        .as_str()
        .expect("data");
    assert!(data.starts_with("data:application/pdf;base64,"));
}

#[test]
fn inline_audio_becomes_an_input_audio_block() {
    let media = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("audio/wav").expect("mime"),
    );
    let message = Message::new(Role::User, vec![Part::text("listen"), Part::Media(media)]);
    let request = ModelRequest::new(model().expect("model"), vec![message]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["content"][1]["type"], "input_audio");
    assert_eq!(
        body["messages"][0]["content"][1]["input_audio"]["format"],
        "wav"
    );
    assert_eq!(
        body["messages"][0]["content"][1]["input_audio"]["data"],
        "AQID"
    );
}

#[test]
fn an_unsupported_audio_format_is_a_typed_error() {
    let media = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1]),
        MimeType::new("audio/flac").expect("mime"),
    );
    let message = Message::new(Role::User, vec![Part::Media(media)]);
    let request = ModelRequest::new(model().expect("model"), vec![message]);
    assert!(
        build(
            &model().expect("model"),
            &continuity().expect("continuity"),
            &Quirks::new(),
            &request
        )
        .is_err()
    );
}

#[test]
fn video_media_is_rejected_on_the_chat_wire() {
    let media = MediaPart::new(
        MediaKind::Video,
        MediaSource::Inline(vec![1]),
        MimeType::new("video/mp4").expect("mime"),
    );
    let message = Message::new(Role::User, vec![Part::Media(media)]);
    let request = ModelRequest::new(model().expect("model"), vec![message]);
    assert!(
        build(
            &model().expect("model"),
            &continuity().expect("continuity"),
            &Quirks::new(),
            &request
        )
        .is_err()
    );
}
