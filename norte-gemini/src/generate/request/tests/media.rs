//! Tests for the media parts of a request: inline data, file data and the
//! typed errors for a source the wire cannot carry.

use super::super::*;
use super::fixtures::{continuity, model};
use norte_core::{CallId, MediaKind, MediaPart, MediaSource, MimeType, Part, Role, ToolResultPart};

#[test]
fn a_tool_result_carries_inline_media_in_its_parts() {
    let call_id = CallId::new();
    let result = ToolResultPart {
        call_id,
        parts: vec![
            Part::text("the chart"),
            Part::Media(MediaPart::new(
                MediaKind::Image,
                MediaSource::Inline(vec![1, 2, 3]),
                MimeType::new("image/png").expect("mime"),
            )),
        ],
        structured: Some(serde_json::json!({ "rows": 12 })),
        is_error: false,
    };
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(result)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    let response = &body["contents"][0]["parts"][0]["functionResponse"];
    assert_eq!(response["response"]["result"], "the chart");
    assert_eq!(response["parts"][0]["inlineData"]["mimeType"], "image/png");
    assert_eq!(response["parts"][0]["inlineData"]["data"], "AQID");
}

#[test]
fn a_structured_only_tool_result_with_media_keeps_the_json() {
    let call_id = CallId::new();
    let result = ToolResultPart {
        call_id,
        parts: vec![Part::Media(MediaPart::new(
            MediaKind::Image,
            MediaSource::Inline(vec![1, 2, 3]),
            MimeType::new("image/png").expect("mime"),
        ))],
        structured: Some(serde_json::json!({ "rows": 12 })),
        is_error: false,
    };
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(result)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    let response = &body["contents"][0]["parts"][0]["functionResponse"];
    assert_eq!(
        response["response"]["result"],
        serde_json::json!({ "rows": 12 })
    );
    assert_eq!(response["parts"][0]["inlineData"]["mimeType"], "image/png");
}

#[test]
fn media_from_a_url_in_a_tool_result_is_a_typed_error() {
    let call_id = CallId::new();
    let result = ToolResultPart {
        call_id,
        parts: vec![Part::Media(MediaPart::new(
            MediaKind::Image,
            MediaSource::Url("https://example.test/a.png".to_owned()),
            MimeType::new("image/png").expect("mime"),
        ))],
        structured: None,
        is_error: false,
    };
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(result)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let error = build(&model(), &continuity(), &request).expect_err("refused");
    assert!(
        matches!(error, Error::Capability { ref feature, .. } if feature.contains("tool result")),
        "unexpected error: {error}"
    );
}

#[test]
fn inline_image_uses_inline_data() {
    let media = MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        norte_core::MimeType::new("image/png").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["contents"][0]["parts"][0]["inlineData"]["mimeType"],
        "image/png"
    );
    assert_eq!(
        body["contents"][0]["parts"][0]["inlineData"]["data"],
        "AQID"
    );
}

#[test]
fn audio_and_video_use_inline_data() {
    let audio = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1, 2, 3]),
        norte_core::MimeType::new("audio/wav").expect("mime"),
    );
    let video = MediaPart::new(
        MediaKind::Video,
        MediaSource::Url("https://example.test/a.mp4".to_owned()),
        norte_core::MimeType::new("video/mp4").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(
            Role::User,
            vec![Part::Media(audio), Part::Media(video)],
        )],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["contents"][0]["parts"][0]["inlineData"]["mimeType"],
        "audio/wav"
    );
    assert_eq!(
        body["contents"][0]["parts"][1]["fileData"]["mimeType"],
        "video/mp4"
    );
}
