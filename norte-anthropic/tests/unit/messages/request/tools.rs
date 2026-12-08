//! Tool declarations and media blocks.

use super::shared::*;

#[test]
fn inline_image_becomes_a_base64_source() {
    let media = MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("image/png").expect("mime"),
    );
    let request = ModelRequest::new(
        model(),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["messages"][0]["content"][0]["type"], "image");
    assert_eq!(
        body["messages"][0]["content"][0]["source"]["type"],
        "base64"
    );
    assert_eq!(
        body["messages"][0]["content"][0]["source"]["media_type"],
        "image/png"
    );
}

#[test]
fn function_tools_use_input_schema() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["tools"][0]["name"], "lookup");
    assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
}

#[test]
fn a_provider_tool_is_emitted_verbatim() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("web_search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderSchema,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: Some(serde_json::json!({
            "type": "web_search_20250305",
            "name": "web_search",
        })),
    }];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["tools"][0]["type"], "web_search_20250305");
}

#[test]
fn a_provider_tool_without_a_declaration_is_a_typed_error() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("web_search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderSchema,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let error = build(&model(), &continuity(), &request).expect_err("error");
    assert!(matches!(error, Error::Capability { .. }));
}
