//! Tests for the `contents` of a request: roles, merging, replay and media.

use super::super::*;
use super::fixtures::{continuity, model};
use norte_core::{
    CallId, ContinuityAdapter, Part, ProviderTool, ProviderToolCallPart, ProviderToolResultPart,
    ReasoningPart, ReasoningVisibility, Role, ToolCallPart, ToolResultPart,
};

#[test]
fn leading_instructions_become_the_system_instruction() {
    let request = ModelRequest::new(
        model(),
        vec![Message::system("be terse"), Message::user("hi")],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["systemInstruction"]["parts"][0]["text"], "be terse");
    assert_eq!(body["contents"][0]["role"], "user");
    assert_eq!(body["contents"][0]["parts"][0]["text"], "hi");
}

#[test]
fn a_mid_run_instruction_merges_into_the_user_turn() {
    let request = ModelRequest::new(
        model(),
        vec![
            Message::user("hello"),
            Message::assistant("hi"),
            Message::system("be terse"),
            Message::user("continue"),
        ],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(body.get("systemInstruction").is_none());
    let contents = body["contents"].as_array().expect("contents");
    assert_eq!(contents.len(), 3);
    assert_eq!(contents[2]["role"], "user");
    assert_eq!(contents[2]["parts"].as_array().expect("parts").len(), 2);
}

#[test]
fn a_model_turn_uses_the_model_role() {
    let request = ModelRequest::new(
        model(),
        vec![Message::user("hi"), Message::assistant("hello")],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["role"], "model");
}

#[test]
fn tool_call_replays_verbatim_with_its_signature() {
    let part = serde_json::json!({
        "functionCall": { "name": "lookup", "args": { "q": 1 } },
        "thoughtSignature": "sig",
    });
    let token = continuity().build(&part).expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id: CallId::new(),
            name: "lookup".parse().expect("valid tool name"),
            arguments: serde_json::json!({ "q": 1 }),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(model(), vec![Message::user("go"), assistant]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["parts"][0], part);
}

#[test]
fn provider_code_execution_replays_verbatim() {
    let call = serde_json::json!({
        "executableCode": { "language": "PYTHON", "code": "1+1" },
    });
    let result = serde_json::json!({
        "codeExecutionResult": { "outcome": "OUTCOME_OK", "output": "2" },
    });
    let call_id = CallId::new();
    let tool = ProviderTool {
        namespace: "google".to_owned(),
        name: "code_execution".to_owned(),
    };
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::ProviderToolCall(ProviderToolCallPart {
                call_id,
                tool: tool.clone(),
                input: call["executableCode"].clone(),
                continuity: Some(continuity().build(&call).expect("call token")),
            }),
            Part::ProviderToolResult(ProviderToolResultPart {
                call_id,
                tool,
                output: result["codeExecutionResult"].clone(),
                citations: Vec::new(),
                continuity: Some(continuity().build(&result).expect("result token")),
            }),
        ],
    );
    let request = ModelRequest::new(model(), vec![Message::user("go"), assistant]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["parts"][0], call);
    assert_eq!(body["contents"][1]["parts"][1], result);
}

#[test]
fn tool_result_becomes_a_function_response() {
    let call_id = CallId::new();
    let token = continuity()
        .build(&serde_json::json!({
            "functionCall": { "name": "lookup", "args": {} },
        }))
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id,
            name: "lookup".parse().expect("valid tool name"),
            arguments: serde_json::json!({}),
            continuity: Some(token),
        })],
    );
    let tool = Message::new(
        Role::Tool,
        vec![Part::ToolResult(ToolResultPart::text(call_id, "42"))],
    );
    let request = ModelRequest::new(model(), vec![assistant, tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["role"], "user");
    assert_eq!(
        body["contents"][1]["parts"][0]["functionResponse"]["name"],
        "lookup"
    );
    assert_eq!(
        body["contents"][1]["parts"][0]["functionResponse"]["response"]["result"],
        "42"
    );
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
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(rendered)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["contents"][0]["parts"][0]["functionResponse"]["response"]["result"],
        "rendered text"
    );

    let structured_only = ToolResultPart {
        call_id,
        parts: Vec::new(),
        structured: Some(serde_json::json!({ "answer": 42 })),
        is_error: false,
    };
    let tool = Message::new(Role::Tool, vec![Part::ToolResult(structured_only)]);
    let request = ModelRequest::new(model(), vec![tool]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(
        body["contents"][0]["parts"][0]["functionResponse"]["response"]["result"],
        serde_json::json!({ "answer": 42 })
    );
}

#[test]
fn consecutive_same_role_turns_merge() {
    let request = ModelRequest::new(model(), vec![Message::user("a"), Message::user("b")]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"].as_array().expect("contents").len(), 1);
    assert_eq!(body["contents"][0]["parts"][1]["text"], "b");
}

#[test]
fn thinking_text_is_replayed_verbatim() {
    let part = serde_json::json!({ "text": "why", "thought": true, "thoughtSignature": "sig" });
    let token = continuity().build(&part).expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Full,
            text: "why".to_owned(),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(model(), vec![Message::user("go"), assistant]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["contents"][1]["parts"][0], part);
}
