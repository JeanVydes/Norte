//! One aspect of the mapping, with the cases that pin it.

use super::shared::*;
use norte_core::*;
use norte_http::Quirks;
use serde_json::json;

#[test]
fn leading_instructions_are_coalesced_into_one_system_message() {
    let request = ModelRequest::new(
        model().expect("model"),
        vec![
            Message::system("first"),
            Message::developer("second"),
            Message::user("hi"),
        ],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    let messages = body["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[0]["content"], "first\n\nsecond");
    assert_eq!(messages[1]["role"], "user");
}

#[test]
fn a_mid_run_instruction_keeps_the_system_role_inline() {
    let request = ModelRequest::new(
        model().expect("model"),
        vec![
            Message::user("hello"),
            Message::assistant("hi"),
            Message::developer("be terse"),
            Message::user("continue"),
        ],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    let messages = body["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[2]["role"], "system");
    assert_eq!(messages[2]["content"], "be terse");
    assert_eq!(messages[3]["role"], "user");
}

#[test]
fn assistant_tool_calls_and_tool_results_reuse_vendor_ids() {
    let call_id = CallId::new();
    let token = continuity()
        .expect("continuity")
        .build(&serde_json::json!({ "call_id": "call_1" }))
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::text("using tool"),
            Part::ToolCall(ToolCallPart {
                call_id,
                name: "lookup".parse().expect("valid tool name"),
                arguments: serde_json::json!({ "q": 1 }),
                continuity: Some(token),
            }),
        ],
    );
    let tool = Message::tool(vec![ToolResultPart::text(call_id, "42")]);
    let request = ModelRequest::new(model().expect("model"), vec![assistant, tool]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["role"], "assistant");
    assert_eq!(body["messages"][0]["content"], "using tool");
    assert_eq!(body["messages"][0]["tool_calls"][0]["id"], "call_1");
    assert_eq!(
        body["messages"][0]["tool_calls"][0]["function"]["name"],
        "lookup"
    );
    assert_eq!(body["messages"][1]["role"], "tool");
    assert_eq!(body["messages"][1]["tool_call_id"], "call_1");
    assert_eq!(body["messages"][1]["content"], "42");
}

#[test]
fn a_tool_result_sends_text_and_falls_back_to_structured() {
    let call_id = CallId::new();
    let rendered = ToolResultPart {
        call_id,
        parts: vec![Part::text("rendered text")],
        structured: Some(json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(model().expect("model"), vec![Message::tool(vec![rendered])]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["content"], "rendered text");

    let structured_only = ToolResultPart {
        call_id,
        parts: Vec::new(),
        structured: Some(json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::tool(vec![structured_only])],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["content"], "{\"answer\":42}");
}

#[test]
fn an_assistant_refusal_is_re_emitted() {
    let message = Message::new(
        Role::Assistant,
        vec![Part::Refusal(RefusalPart {
            text: "I cannot help".to_owned(),
        })],
    );
    let request = ModelRequest::new(model().expect("model"), vec![message]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["role"], "assistant");
    assert_eq!(body["messages"][0]["refusal"], "I cannot help");
}

#[test]
fn an_assistant_audio_turn_is_replayed_by_reference() {
    let mut metadata = MediaMetadata::default();
    metadata.transcript = Some("hi".to_owned());
    metadata
        .extension
        .insert("openai.audio_id".to_owned(), json!("audio_1"));
    let media = MediaPart {
        kind: MediaKind::Audio,
        source: MediaSource::Inline(vec![1, 2, 3]),
        mime: MimeType::new("audio/pcm16").expect("mime"),
        metadata,
    };
    let message = Message::new(Role::Assistant, vec![Part::Media(media)]);
    let request = ModelRequest::new(model().expect("model"), vec![message]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["role"], "assistant");
    assert_eq!(body["messages"][0]["audio"]["id"], "audio_1");
}
