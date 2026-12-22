use super::shared::*;
use norte_core::{
    CacheKey, CallId, Message, ModelRequest, Part, Role, ToolCallPart, ToolResultPart,
};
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
fn unsupported_breakpoint_quirk_keeps_cache_key() {
    let mut request = ModelRequest::new(
        model().expect("model"),
        vec![Message::user("one"), Message::user("two")],
    )
    .with_cache_key(CacheKey::new("conv-1").expect("cache key"));
    request.cache_boundaries = vec![1, 2];
    let quirks = [Quirk::NoPromptCacheBreakpoints].into_iter().collect();

    let body = quirked(&quirks, &request).expect("Codex Responses body");

    assert_eq!(body["prompt_cache_key"], "conv-1");
    for item in body["input"].as_array().expect("input") {
        for block in item["content"].as_array().expect("content") {
            assert!(block.get("prompt_cache_breakpoint").is_none());
        }
    }
}

#[test]
fn cache_boundaries_account_for_extracted_leading_instructions() {
    // Native messages: [System, Developer, User(u1), Assistant(a1), User(u2)].
    // Boundaries [2, 5]: 2 ends the extracted instructions (not representable
    // on Responses' plain `instructions` string, must NOT shift onto u1);
    // 5 ends User(u2) at input[2].
    let mut request = ModelRequest::new(
        model().expect("model"),
        vec![
            Message::system("sys"),
            Message::developer("dev"),
            Message::user("u1"),
            Message::assistant("a1"),
            Message::user("u2"),
        ],
    );
    request.cache_boundaries = vec![2, 5];
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["instructions"], "sys\n\ndev");
    assert!(
        body["input"][0]["content"][0]
            .get("prompt_cache_breakpoint")
            .is_none(),
        "instruction boundary must not shift onto first user message"
    );
    assert!(
        body["input"][1]["content"][0]
            .get("prompt_cache_breakpoint")
            .is_none()
    );
    assert_eq!(
        body["input"][2]["content"][0]["prompt_cache_breakpoint"]["mode"],
        "explicit"
    );
}

#[test]
fn boundary_on_tool_result_does_not_misplace_breakpoint_onto_prior_message() {
    let call = CallId::new();
    let mut request = ModelRequest::new(
        model().expect("model"),
        vec![
            Message::system("sys"),
            Message::user("run"),
            Message::new(
                Role::Assistant,
                vec![Part::ToolCall(ToolCallPart {
                    call_id: call,
                    name: "read".parse().expect("tool"),
                    arguments: serde_json::json!({}),
                    continuity: None,
                })],
            ),
            Message::tool(vec![ToolResultPart::text(call, "ok")]),
        ],
    );
    request.cache_boundaries = vec![4];
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert!(
        body["input"][0]["content"][0]
            .get("prompt_cache_breakpoint")
            .is_none(),
        "boundary on function_call_output must not mark unrelated prior user message"
    );
}
