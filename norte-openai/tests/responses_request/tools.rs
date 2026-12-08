use super::shared::*;
use norte_core::ContinuityAdapter;
use norte_core::{
    CallId, MediaKind, MediaPart, MediaSource, Message, MimeType, ModelRequest, Part, Role,
    ToolCallPart, ToolResultPart,
};

#[test]
fn tool_call_and_result_reuse_the_vendor_call_id() {
    let call_id = CallId::new();
    let token = continuity()
        .expect("continuity")
        .build(&serde_json::json!({ "call_id": "call_1", "id": "fc_1" }))
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id,
            name: "lookup".parse().expect("valid tool name"),
            arguments: serde_json::json!({ "q": 1 }),
            continuity: Some(token),
        })],
    );
    let tool = Message::new(
        Role::Tool,
        vec![Part::ToolResult(ToolResultPart::text(call_id, "42"))],
    );
    let request = ModelRequest::new(model().expect("model"), vec![assistant, tool]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0]["type"], "function_call");
    assert_eq!(body["input"][0]["call_id"], "call_1");
    assert_eq!(body["input"][0]["id"], "fc_1");
    assert_eq!(body["input"][0]["arguments"], "{\"q\":1}");
    assert_eq!(body["input"][1]["type"], "function_call_output");
    assert_eq!(body["input"][1]["call_id"], "call_1");
    assert_eq!(body["input"][1]["output"], "42");
}

#[test]
fn a_tool_result_sends_text_and_falls_back_to_structured() {
    let call_id = CallId::new();
    let rendered = ToolResultPart {
        call_id,
        parts: vec![Part::text("rendered text")],
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(rendered)])],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0]["output"], "rendered text");

    let structured_only = ToolResultPart {
        call_id,
        parts: Vec::new(),
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(
            Role::Tool,
            vec![Part::ToolResult(structured_only)],
        )],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0]["output"], "{\"answer\":42}");
}

#[test]
fn a_tool_result_carries_media_in_its_output_blocks() {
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
        structured: None,
        is_error: false,
    };
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(result)])],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    let output = &body["input"][0]["output"];
    assert_eq!(output[0]["type"], "input_text");
    assert_eq!(output[0]["text"], "the chart");
    assert_eq!(output[1]["type"], "input_image");
    assert!(
        output[1]["image_url"]
            .as_str()
            .expect("url")
            .starts_with("data:image/png;base64,")
    );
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
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(result)])],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    let output = &body["input"][0]["output"];
    assert_eq!(output[0]["type"], "input_text");
    assert_eq!(output[0]["text"], "{\"answer\":42}");
    assert_eq!(output[1]["type"], "input_image");
}

#[test]
fn inline_image_becomes_a_data_url() {
    let media = MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("image/png").expect("mime"),
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    let url = body["input"][0]["content"][0]["image_url"]
        .as_str()
        .expect("url");
    assert!(url.starts_with("data:image/png;base64,"));
}

#[test]
fn audio_and_video_travel_as_input_files() {
    let audio = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("audio/wav").expect("mime"),
    );
    let video = MediaPart::new(
        MediaKind::Video,
        MediaSource::Url("https://example.test/a.mp4".to_owned()),
        MimeType::new("video/mp4").expect("mime"),
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(
            Role::User,
            vec![Part::Media(audio), Part::Media(video)],
        )],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0]["content"][0]["type"], "input_file");
    assert_eq!(body["input"][0]["content"][0]["filename"], "upload.wav");
    assert_eq!(body["input"][0]["content"][1]["type"], "input_file");
    assert_eq!(
        body["input"][0]["content"][1]["file_url"],
        "https://example.test/a.mp4"
    );
}
