use super::shared::*;
use norte_core::ContinuityAdapter;
use norte_core::{
    CallId, Message, ModelRequest, Part, ProviderTool, ProviderToolCallPart,
    ProviderToolResultPart, ReasoningEffort, ReasoningPart, ReasoningRequest, ReasoningVisibility,
    Role, ToolKind, ToolName, ToolSpec,
};

#[test]
fn function_tools_are_flattened() {
    let request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    let mut request = request;
    request.tools = vec![ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["name"], "lookup");
    assert_eq!(body["tools"][0]["strict"], false);
}

#[test]
fn reasoning_item_is_echoed_verbatim() {
    let item = serde_json::json!({
        "type": "reasoning",
        "id": "rs_1",
        "encrypted_content": "abc",
    });
    let token = continuity()
        .expect("continuity")
        .build(&item)
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Redacted,
            text: String::new(),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![assistant, Message::user("again")],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0], item);
    assert_eq!(body["input"][1]["content"][0]["text"], "again");
}

#[test]
fn every_reasoning_effort_maps_to_its_wire_name() {
    for (effort, name) in [
        (ReasoningEffort::Minimal, "minimal"),
        (ReasoningEffort::Low, "low"),
        (ReasoningEffort::Medium, "medium"),
        (ReasoningEffort::High, "high"),
        (ReasoningEffort::XHigh, "xhigh"),
        (ReasoningEffort::Max, "max"),
    ] {
        let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
        request.reasoning = ReasoningRequest::Effort(effort);
        let body = build(
            &model().expect("model"),
            &continuity().expect("continuity"),
            &request,
        )
        .expect("build");
        assert_eq!(body["reasoning"]["effort"], name);
    }
}

#[test]
fn provider_tool_items_are_replayed_verbatim() {
    let call = serde_json::json!({
        "type": "web_search_call",
        "id": "ws_1",
        "status": "completed",
        "action": { "type": "search", "query": "rust" },
    });
    let result = serde_json::json!({
        "type": "file_search_call",
        "id": "fs_1",
        "status": "completed",
        "results": [{ "file_id": "f_1", "text": "fast" }],
    });
    let adapter = continuity().expect("continuity");
    let call_id = CallId::new();
    let tool = ProviderTool {
        namespace: "openai".to_owned(),
        name: "web_search".to_owned(),
    };
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::ProviderToolCall(ProviderToolCallPart {
                call_id,
                tool: tool.clone(),
                input: call.clone(),
                continuity: Some(adapter.build(&call).expect("call token")),
            }),
            Part::ProviderToolResult(ProviderToolResultPart {
                call_id,
                tool,
                output: result.clone(),
                citations: Vec::new(),
                continuity: Some(adapter.build(&result).expect("result token")),
            }),
        ],
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![assistant, Message::user("again")],
    );
    let body = build(&model().expect("model"), &adapter, &request).expect("build");
    assert_eq!(body["input"][0], call);
    assert_eq!(body["input"][1], result);
}

#[test]
fn assistant_items_preserve_chronological_order_and_automatic_includes_encrypted() {
    let item = serde_json::json!({
        "type": "reasoning",
        "id": "rs_order",
        "encrypted_content": "enc",
    });
    let adapter = continuity().expect("continuity");
    let token = adapter.build(&item).expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::Reasoning(ReasoningPart {
                visibility: ReasoningVisibility::Redacted,
                text: String::new(),
                continuity: Some(token),
            }),
            Part::text("after reasoning"),
        ],
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![assistant, Message::user("next")],
    );
    let body = build(&model().expect("model"), &adapter, &request).expect("build");
    assert_eq!(body["input"][0]["type"], "reasoning");
    assert_eq!(body["input"][1]["type"], "message");
    assert_eq!(body["input"][1]["content"][0]["text"], "after reasoning");
    assert!(
        body["include"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|v| v == "reasoning.encrypted_content"))
    );
}

#[test]
fn foreign_reasoning_token_drops_outside_tool_loop_and_blocks_mid_loop() {
    let other_model = ModelRef::new(
        ProviderId::new("openai").expect("provider"),
        ModelId::new("gpt-5-mini").expect("model"),
    );
    let foreign =
        OpenAiContinuity::new(WireFamily::new(WIRE_RESPONSES).expect("wire"), other_model)
            .build(&serde_json::json!({
                "type": "reasoning",
                "id": "rs_foreign",
                "encrypted_content": "secret",
            }))
            .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::Reasoning(ReasoningPart {
                visibility: ReasoningVisibility::Redacted,
                text: String::new(),
                continuity: Some(foreign.clone()),
            }),
            Part::text("hello"),
        ],
    );
    let dropped_req = ModelRequest::new(
        model().expect("model"),
        vec![assistant, Message::user("continue")],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &dropped_req,
    )
    .expect("dropped cleanly");
    assert_eq!(body["input"][0]["type"], "message");

    let pending_call = Message::new(
        Role::Assistant,
        vec![
            Part::Reasoning(ReasoningPart {
                visibility: ReasoningVisibility::Redacted,
                text: String::new(),
                continuity: Some(foreign),
            }),
            Part::ToolCall(norte_core::ToolCallPart {
                call_id: CallId::new(),
                name: ToolName::new("read").expect("name"),
                arguments: serde_json::json!({}),
                continuity: None,
            }),
        ],
    );
    let blocked_req = ModelRequest::new(model().expect("model"), vec![pending_call]);
    let err = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &blocked_req,
    )
    .expect_err("mid-tool-loop foreign token must block");
    assert!(matches!(err, norte_core::Error::ContinuityBlocked(_)));
}

#[test]
fn disabled_reasoning_omits_same_model_reasoning_item() {
    let item = serde_json::json!({
        "type": "reasoning",
        "id": "rs_disabled",
        "encrypted_content": "enc",
    });
    let adapter = continuity().expect("continuity");
    let token = adapter.build(&item).expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::Reasoning(ReasoningPart {
                visibility: ReasoningVisibility::Redacted,
                text: String::new(),
                continuity: Some(token),
            }),
            Part::text("visible"),
        ],
    );
    let mut request = ModelRequest::new(
        model().expect("model"),
        vec![assistant, Message::user("next")],
    );
    request.reasoning = ReasoningRequest::Disabled;
    let body = build(&model().expect("model"), &adapter, &request).expect("build");
    assert_eq!(body["input"][0]["type"], "message");
    assert_eq!(body["input"][0]["content"][0]["text"], "visible");
}
