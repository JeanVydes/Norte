//! How parts become content blocks: text, media, extensions and tool results.

use super::shared::*;

#[test]
fn tool_use_and_tool_result_reuse_the_vendor_id() {
    let call_id = CallId::new();
    let token = continuity()
        .build(&serde_json::json!({ "tool_use_id": "toolu_1" }))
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
    let request = ModelRequest::new(model(), vec![assistant, tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["role"], "assistant");
    assert_eq!(body["messages"][0]["content"][0]["type"], "tool_use");
    assert_eq!(body["messages"][0]["content"][0]["id"], "toolu_1");
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(body["messages"][1]["content"][0]["type"], "tool_result");
    assert_eq!(body["messages"][1]["content"][0]["tool_use_id"], "toolu_1");
    assert_eq!(body["messages"][1]["content"][0]["content"], "42");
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
        model(),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(rendered)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["messages"][0]["content"][0]["content"],
        "rendered text"
    );

    let structured_only = ToolResultPart {
        call_id,
        parts: Vec::new(),
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let request = ModelRequest::new(
        model(),
        vec![Message::new(
            Role::Tool,
            vec![Part::ToolResult(structured_only)],
        )],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["messages"][0]["content"][0]["content"],
        "{\"answer\":42}"
    );
}

#[test]
fn a_tool_result_carries_media_in_its_content_blocks() {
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
        model(),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(result)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    let content = &body["messages"][0]["content"][0]["content"];
    assert_eq!(content[0]["type"], "text");
    assert_eq!(content[0]["text"], "the chart");
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["source"]["media_type"], "image/png");
    assert_eq!(content[1]["source"]["data"], "AQID");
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
        model(),
        vec![Message::new(Role::Tool, vec![Part::ToolResult(result)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    let content = &body["messages"][0]["content"][0]["content"];
    assert_eq!(content[0]["type"], "text");
    assert_eq!(content[0]["text"], "{\"answer\":42}");
    assert_eq!(content[1]["type"], "image");
}

#[test]
fn thinking_blocks_are_replayed_verbatim() {
    let block = serde_json::json!({
        "type": "thinking",
        "thinking": "why",
        "signature": "sig",
    });
    let token = continuity().build(&block).expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Full,
            text: "why".to_owned(),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(model(), vec![assistant, Message::user("again")]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0], block);
}

#[test]
fn provider_tool_blocks_are_replayed_verbatim() {
    let call_block = serde_json::json!({
        "type": "server_tool_use",
        "id": "srvtoolu_1",
        "name": "web_search",
        "input": {"query": "rust"},
    });
    let result_block = serde_json::json!({
        "type": "web_search_tool_result",
        "tool_use_id": "srvtoolu_1",
        "content": [{"type": "web_search_result", "url": "https://rust-lang.org"}],
    });
    let adapter = continuity();
    let call_id = CallId::new();
    let tool = ProviderTool {
        namespace: "anthropic".to_owned(),
        name: "web_search".to_owned(),
    };
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::ProviderToolCall(ProviderToolCallPart {
                call_id,
                tool: tool.clone(),
                input: call_block["input"].clone(),
                continuity: Some(adapter.build(&call_block).expect("call token")),
            }),
            Part::ProviderToolResult(ProviderToolResultPart {
                call_id,
                tool,
                output: result_block["content"].clone(),
                citations: Vec::new(),
                continuity: Some(adapter.build(&result_block).expect("result token")),
            }),
        ],
    );
    let request = ModelRequest::new(model(), vec![assistant]);
    let body = build(&model(), &adapter, &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0], call_block);
    assert_eq!(body["messages"][0]["content"][1], result_block);
}

#[test]
fn user_message_extensions_round_trip_verbatim() {
    let block = serde_json::json!({
        "type": "server_tool_use",
        "id": "srvtoolu_1",
        "name": "web_search",
        "input": { "query": "rust" },
    });
    let request = ModelRequest::new(
        model(),
        vec![Message::new(
            Role::User,
            vec![Part::Extension(ExtensionPart {
                namespace: "anthropic".to_owned(),
                data: block.clone(),
            })],
        )],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0], block);
}

#[test]
fn audio_media_is_rejected() {
    let media = MediaPart::new(
        MediaKind::Audio,
        MediaSource::Inline(vec![1]),
        MimeType::new("audio/wav").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    assert!(build(&model(), &continuity(), &request).is_err());
}

#[test]
fn video_media_is_rejected() {
    let media = MediaPart::new(
        MediaKind::Video,
        MediaSource::Inline(vec![1]),
        MimeType::new("video/mp4").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    assert!(build(&model(), &continuity(), &request).is_err());
}
