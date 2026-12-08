//! The cache breakpoints and the TTL they carry.

use super::shared::*;

#[test]
fn cache_boundaries_mark_content_blocks() {
    let mut request = ModelRequest::new(model(), vec![Message::user("one"), Message::user("two")]);
    request.cache_boundaries = vec![2];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(
        body["messages"][0]["content"][0]
            .get("cache_control")
            .is_none()
    );
    assert_eq!(
        body["messages"][1]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
}

#[test]
fn a_cache_ttl_extension_reaches_every_breakpoint() {
    let mut request = ModelRequest::new(
        model(),
        vec![Message::system("rules"), Message::user("one")],
    );
    request.cache_boundaries = vec![1, 2];
    request.extensions.insert(
        "anthropic.messages:cache_control_ttl".parse().expect("key"),
        json!("1h"),
    );

    let body = build(&model(), &continuity(), &request).expect("build");

    assert_eq!(body["system"][0]["cache_control"]["ttl"], "1h");
    assert_eq!(
        body["messages"][0]["content"][0]["cache_control"]["ttl"],
        "1h"
    );
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
}

#[test]
fn a_cache_ttl_that_is_not_one_of_the_two_is_the_default() {
    for ttl in [json!("2h"), json!(60), json!(null)] {
        let mut request = ModelRequest::new(model(), vec![Message::user("one")]);
        request.cache_boundaries = vec![1];
        request.extensions.insert(
            "anthropic.messages:cache_control_ttl".parse().expect("key"),
            ttl.clone(),
        );
        let body = build(&model(), &continuity(), &request).expect("build");
        let marker = &body["messages"][0]["content"][0]["cache_control"];
        assert_eq!(marker, &json!({ "type": "ephemeral" }), "{ttl}");
    }
}

#[test]
fn a_cache_boundary_never_lands_on_a_thinking_block() {
    let token = continuity()
        .build(&json!({
            "type": "thinking",
            "thinking": "why",
            "signature": "sig",
        }))
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![
            Part::Reasoning(ReasoningPart {
                visibility: ReasoningVisibility::Full,
                text: "why".to_owned(),
                continuity: Some(token),
            }),
            Part::text("answer"),
        ],
    );
    let mut request = ModelRequest::new(model(), vec![assistant]);
    request.cache_boundaries = vec![1];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(
        body["messages"][0]["content"][0]
            .get("cache_control")
            .is_none(),
        "thinking blocks cannot carry cache_control"
    );
    assert_eq!(
        body["messages"][0]["content"][1]["cache_control"]["type"],
        "ephemeral"
    );
}

#[test]
fn a_thinking_only_message_gets_no_cache_marker() {
    let token = continuity()
        .build(&json!({
            "type": "thinking",
            "thinking": "why",
            "signature": "sig",
        }))
        .expect("token");
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Full,
            text: "why".to_owned(),
            continuity: Some(token),
        })],
    );
    let mut request = ModelRequest::new(model(), vec![assistant]);
    request.cache_boundaries = vec![1];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert!(
        body["messages"][0]["content"][0]
            .get("cache_control")
            .is_none()
    );
}

#[test]
fn a_boundary_on_the_system_prefix_marks_the_system_block() {
    let mut request =
        ModelRequest::new(model(), vec![Message::system("rules"), Message::user("hi")]);
    request.cache_boundaries = vec![1];
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
}
