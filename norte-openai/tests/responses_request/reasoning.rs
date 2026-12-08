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
