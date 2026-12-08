//! The `tool_choice` spelling.

use super::shared::*;

#[test]
fn a_tool_choice_is_spelled_for_this_wire() {
    let tool = ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    };
    for (choice, kind) in [
        (ToolChoice::Auto, "auto"),
        (ToolChoice::None, "none"),
        (ToolChoice::Required, "any"),
    ] {
        let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
        request.tools = vec![tool.clone()];
        request.params.tool_choice = Some(choice);
        let body = build(&model(), &continuity(), &request).expect("build");
        assert_eq!(body["tool_choice"]["type"], kind);
    }

    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![tool];
    request.params.tool_choice = Some(ToolChoice::Tool(ToolName::new("lookup").expect("name")));
    request.params.disable_parallel_tool_use = Some(true);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["tool_choice"]["type"], "tool");
    assert_eq!(body["tool_choice"]["name"], "lookup");
    assert_eq!(body["tool_choice"]["disable_parallel_tool_use"], true);
}
