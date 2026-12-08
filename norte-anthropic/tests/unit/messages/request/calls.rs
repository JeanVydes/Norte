//! The call index that maps a neutral call id to the vendor tool-use id.

use super::shared::*;

#[test]
fn continuity_adapter_is_used_for_the_call_index() {
    let token = continuity()
        .build(&serde_json::json!({ "tool_use_id": "toolu_9" }))
        .expect("token");
    let call_id = CallId::new();
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id,
            name: "x".parse().expect("valid tool name"),
            arguments: serde_json::json!({}),
            continuity: Some(token),
        })],
    );
    let request = ModelRequest::new(model(), vec![assistant]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0]["id"], "toolu_9");
}
