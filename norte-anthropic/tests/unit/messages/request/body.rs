//! The body assembly: vendor extension splicing and its collision rules.

use super::shared::*;

#[test]
fn leading_instructions_become_the_system_field() {
    let request = ModelRequest::new(
        model(),
        vec![Message::system("be terse"), Message::user("hi")],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["system"][0]["text"], "be terse");
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["messages"][0]["content"][0]["text"], "hi");
    assert_eq!(body["stream"], true);
}

#[test]
fn a_mid_run_instruction_becomes_a_user_turn() {
    let request = ModelRequest::new(
        model(),
        vec![
            Message::user("hello"),
            Message::assistant("hi"),
            Message::developer("switch to pirate mode"),
            Message::user("continue"),
        ],
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(body.get("system").is_none());
    let messages = body["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[2]["role"], "user");
    assert_eq!(messages[2]["content"][0]["text"], "switch to pirate mode");
    assert_eq!(messages[3]["role"], "user");
}

#[test]
fn default_max_tokens_is_always_present() {
    let request = ModelRequest::new(model(), vec![Message::user("hi")]);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["max_tokens"], DEFAULT_MAX_TOKENS);
}

#[test]
fn vendor_extras_are_spliced_into_the_body() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.extensions.insert(
        "anthropic.messages:metadata"
            .parse()
            .expect("extension key"),
        serde_json::json!({ "trace": "x" }),
    );
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["metadata"]["trace"], "x");
}

#[test]
fn a_vendor_extra_may_not_override_adapter_state() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.extensions.insert(
        "anthropic.messages:model".parse().expect("extension key"),
        serde_json::json!("other"),
    );
    let error = build(&model(), &continuity(), &request).expect_err("collision");
    assert!(matches!(error, Error::Capability { .. }));
}
