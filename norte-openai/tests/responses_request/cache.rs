use super::shared::*;
use norte_core::{
    ExtensionPart, Message, ModelRequest, Part, Role, SESSION_EXTENSION, ToolKind, ToolName,
    ToolSpec,
};
use norte_http::{Quirk, Quirks};

#[test]
fn session_becomes_the_prompt_cache_key() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request
        .extensions
        .insert(SESSION_EXTENSION, serde_json::json!("ses_1"));
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["prompt_cache_key"], "ses_1");
}

#[test]
fn no_prompt_cache_key_quirk_omits_the_key() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request
        .extensions
        .insert(SESSION_EXTENSION, serde_json::json!("ses_1"));
    let quirks: Quirks = [Quirk::NoPromptCacheKey].into_iter().collect();
    let body = quirked(&quirks, &request).expect("build");
    assert!(body.get("prompt_cache_key").is_none());
}

#[test]
fn openai_extension_items_are_replayed_verbatim() {
    let item = serde_json::json!({
        "type": "web_search_call",
        "id": "ws_1",
        "status": "completed",
    });
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Extension(ExtensionPart {
            namespace: "openai".to_owned(),
            data: item.clone(),
        })],
    );
    let request = ModelRequest::new(model().expect("model"), vec![Message::user("q"), assistant]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][1], item);
}

#[test]
fn user_message_extensions_are_replayed_verbatim() {
    let item = serde_json::json!({
        "type": "web_search_call",
        "id": "ws_2",
        "status": "completed",
    });
    let user = Message::new(
        Role::User,
        vec![Part::Extension(ExtensionPart {
            namespace: "openai".to_owned(),
            data: item.clone(),
        })],
    );
    let request = ModelRequest::new(model().expect("model"), vec![user]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["input"][0], item);
}

#[test]
fn a_provider_tool_is_emitted_verbatim() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("web_search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderExecuted,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: Some(serde_json::json!({ "type": "web_search" })),
    }];
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(
        body["tools"][0],
        serde_json::json!({ "type": "web_search" })
    );
}
