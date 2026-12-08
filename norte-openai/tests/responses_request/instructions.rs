use super::shared::*;
use norte_core::{Message, ModelRequest, SESSION_EXTENSION};
use norte_http::Quirk;

#[test]
fn leading_instructions_become_the_instructions_field() {
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::system("be terse"), Message::user("hi")],
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["instructions"], "be terse");
    assert_eq!(body["input"][0]["role"], "user");
    assert_eq!(body["input"][0]["content"][0]["text"], "hi");
    assert_eq!(body["stream"], true);
    assert_eq!(body["store"], false);
}

#[test]
fn a_mid_run_instruction_stays_an_inline_developer_turn() {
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
        &request,
    )
    .expect("build");
    assert!(body.get("instructions").is_none());
    let input = body["input"].as_array().expect("input");
    assert_eq!(input[2]["role"], "developer");
    assert_eq!(input[2]["content"][0]["text"], "be terse");
    assert_eq!(input[3]["role"], "user");
}

#[test]
fn cache_boundaries_place_prompt_cache_breakpoints() {
    let mut request = ModelRequest::new(
        model().expect("model"),
        vec![Message::user("one"), Message::user("two")],
    );
    request.cache_boundaries = vec![1];
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(
        body["input"][0]["content"][0]["prompt_cache_breakpoint"]["mode"],
        "explicit"
    );
    assert!(
        body["input"][1]["content"][0]
            .get("prompt_cache_breakpoint")
            .is_none()
    );
}

#[test]
fn unsupported_breakpoint_quirk_keeps_session_cache_key() {
    let mut request = ModelRequest::new(
        model().expect("model"),
        vec![Message::user("one"), Message::user("two")],
    );
    request.cache_boundaries = vec![1, 2];
    request
        .extensions
        .insert(SESSION_EXTENSION, serde_json::json!("session-1"));
    let quirks = [Quirk::NoPromptCacheBreakpoints].into_iter().collect();

    let body = quirked(&quirks, &request).expect("Codex Responses body");

    assert_eq!(body["prompt_cache_key"], "session-1");
    for item in body["input"].as_array().expect("input") {
        for block in item["content"].as_array().expect("content") {
            assert!(block.get("prompt_cache_breakpoint").is_none());
        }
    }
}
