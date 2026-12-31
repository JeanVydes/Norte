//! How a reasoning request becomes thinking and output configuration.

use super::shared::*;

#[test]
fn every_reasoning_effort_maps_to_output_config() {
    for (effort, name) in [
        (ReasoningEffort::Minimal, "low"),
        (ReasoningEffort::Low, "low"),
        (ReasoningEffort::Medium, "medium"),
        (ReasoningEffort::High, "high"),
        (ReasoningEffort::XHigh, "xhigh"),
        (ReasoningEffort::Max, "max"),
    ] {
        let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
        request.reasoning = ReasoningRequest::Effort(effort);
        let body = build(&model(), &continuity(), &request).expect("build");
        assert_eq!(body["output_config"]["effort"], name);
    }
}

#[test]
fn a_reasoning_budget_enables_thinking() {
    let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(8192);
    request.reasoning = ReasoningRequest::Budget(4096);
    let body = build(&model(), &continuity(), &request).expect("build");
    assert_eq!(body["thinking"]["type"], "enabled");
    assert_eq!(body["thinking"]["budget_tokens"], 4096);
    assert_eq!(body["thinking"]["display"], "summarized");
    assert!(
        body.get("output_config").is_none(),
        "the legacy budget and the current effort are different knobs"
    );
}

#[test]
fn an_adaptive_model_turns_effort_into_adaptive_thinking() {
    let mut request = ModelRequest::new(model_named("claude-opus-4-6"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::High);
    let body = build_for("claude-opus-4-6", &request).expect("build");
    assert_eq!(body["output_config"]["effort"], "high");
    assert_eq!(body["thinking"]["type"], "adaptive");
    assert_eq!(body["thinking"]["display"], "summarized");
}

#[test]
fn a_45_effort_does_not_take_the_adaptive_object() {
    let mut request = ModelRequest::new(model_named("claude-opus-4-5"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::High);
    let body = build_for("claude-opus-4-5", &request).expect("build");
    assert_eq!(body["output_config"]["effort"], "high");
    assert!(
        body.get("thinking").is_none(),
        "4.5 rejects adaptive thinking; a budget is how it thinks"
    );
}

#[test]
fn a_budget_keeps_extended_thinking_on_46() {
    let mut request =
        ModelRequest::new(model_named("claude-sonnet-4-6"), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(8192);
    request.reasoning = ReasoningRequest::Budget(4096);
    let body = build_for("claude-sonnet-4-6", &request).expect("build");
    assert_eq!(body["thinking"]["type"], "enabled");
    assert_eq!(body["thinking"]["budget_tokens"], 4096);
    assert!(body.get("output_config").is_none());
}

#[test]
fn a_disabled_request_turns_thinking_off() {
    let mut request = ModelRequest::new(model_named("claude-sonnet-5"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let body = build_for("claude-sonnet-5", &request).expect("build");
    assert_eq!(body["thinking"]["type"], "disabled");
    assert!(body["thinking"].get("display").is_none());
    assert!(body.get("output_config").is_none());
}

#[test]
fn a_budget_below_the_api_minimum_is_rejected() {
    let mut request = ModelRequest::new(model_named("claude-haiku-4-5"), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(8192);
    request.reasoning = ReasoningRequest::Budget(512);
    let error = build_for("claude-haiku-4-5", &request).expect_err("reject");
    assert!(error.to_string().contains("at least 1024"));
}

#[test]
fn a_budget_must_leave_room_under_max_tokens() {
    let mut request = ModelRequest::new(model_named("claude-haiku-4-5"), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(4096);
    request.reasoning = ReasoningRequest::Budget(4096);
    let error = build_for("claude-haiku-4-5", &request).expect_err("reject");
    assert!(error.to_string().contains("leave room"));
}

#[test]
fn a_budget_on_a_model_without_budget_support_is_an_error() {
    let capabilities = GenerationCapabilities::builder()
        .reasoning(
            Reasoning::builder()
                .supported(true)
                .can_disable(true)
                .efforts([
                    ReasoningEffort::Minimal,
                    ReasoningEffort::Low,
                    ReasoningEffort::Medium,
                    ReasoningEffort::High,
                    ReasoningEffort::XHigh,
                    ReasoningEffort::Max,
                ])
                .build()
                .expect("valid reasoning support"),
        )
        .build()
        .expect("valid generation capabilities");
    let mut request = ModelRequest::new(model_named("claude-opus-4-7"), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(8192);
    request.reasoning = ReasoningRequest::Budget(4096);
    let error = build_for_with("claude-opus-4-7", &capabilities, &request).expect_err("reject");
    assert!(
        error
            .to_string()
            .contains("does not accept a thinking budget")
    );
}

#[test]
fn a_disabled_request_on_a_non_disableable_model_is_an_error() {
    let capabilities = GenerationCapabilities::builder()
        .reasoning(
            Reasoning::builder()
                .supported(true)
                .efforts([
                    ReasoningEffort::Minimal,
                    ReasoningEffort::Low,
                    ReasoningEffort::Medium,
                    ReasoningEffort::High,
                    ReasoningEffort::XHigh,
                    ReasoningEffort::Max,
                ])
                .supports_budget(true)
                .build()
                .expect("valid reasoning support"),
        )
        .build()
        .expect("valid generation capabilities");
    let mut request =
        ModelRequest::new(model_named("claude-sonnet-5-5"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let error = build_for_with("claude-sonnet-5-5", &capabilities, &request).expect_err("reject");
    assert!(error.to_string().contains("does not allow thinking"));
}

#[test]
fn counting_preserves_the_same_budget_effort_and_schema_as_generation() {
    for reasoning in [
        ReasoningRequest::Effort(ReasoningEffort::Max),
        ReasoningRequest::Budget(4096),
    ] {
        let mut request = ModelRequest::new(model(), vec![Message::user("hi")]);
        request.reasoning = reasoning;
        request.params.max_output_tokens = Some(8192);
        request.params.output_schema =
            Some(serde_json::json!({"type":"object","properties":{"choice":{"type":"string"}}}));
        let count = build_count(&model(), &continuity(), &request).expect("count");
        let generation = build(&model(), &continuity(), &request).expect("generate");
        assert_eq!(count.get("output_config"), generation.get("output_config"));
        assert_eq!(count.get("thinking"), generation.get("thinking"));
        assert!(count.pointer("/output_config/format/schema").is_some());
        assert!(count.get("max_tokens").is_none());
    }
}

#[test]
fn foreign_and_disabled_thinking_blocks_never_crash_or_leak() {
    let foreign = continuity_for(&model_named("claude-opus-4-6"))
        .build(&json!({
            "type": "thinking",
            "thinking": "opus thought",
            "signature": "sig_opus",
        }))
        .expect("token");
    let finished = vec![
        Message::new(
            Role::Assistant,
            vec![
                Part::Reasoning(ReasoningPart {
                    visibility: ReasoningVisibility::Full,
                    text: "opus thought".to_owned(),
                    continuity: Some(foreign.clone()),
                }),
                Part::text("reply"),
            ],
        ),
        Message::user("next"),
    ];
    let body = build(
        &model(),
        &continuity(),
        &ModelRequest::new(model(), finished),
    )
    .expect("dropped outside loop");
    assert_eq!(body["messages"][0]["content"][0]["type"], "text");

    let blocked = ModelRequest::new(
        model(),
        vec![Message::new(
            Role::Assistant,
            vec![
                Part::Reasoning(ReasoningPart {
                    visibility: ReasoningVisibility::Full,
                    text: "opus thought".to_owned(),
                    continuity: Some(foreign),
                }),
                Part::ToolCall(ToolCallPart {
                    call_id: CallId::new(),
                    name: ToolName::new("read").expect("name"),
                    arguments: json!({}),
                    continuity: None,
                }),
            ],
        )],
    );
    let err = build(&model(), &continuity(), &blocked).expect_err("mid-loop block");
    assert!(matches!(err, norte_core::Error::ContinuityBlocked(_)));

    let own = continuity()
        .build(&json!({
            "type": "thinking",
            "thinking": "own thought",
            "signature": "sig_own",
        }))
        .expect("token");
    let mut disabled = ModelRequest::new(
        model(),
        vec![
            Message::new(
                Role::Assistant,
                vec![
                    Part::Reasoning(ReasoningPart {
                        visibility: ReasoningVisibility::Full,
                        text: "own thought".to_owned(),
                        continuity: Some(own),
                    }),
                    Part::text("visible"),
                ],
            ),
            Message::user("again"),
        ],
    );
    disabled.reasoning = ReasoningRequest::Disabled;
    let body = build(&model(), &continuity(), &disabled).expect("disabled build");
    assert_eq!(body["messages"][0]["content"][0]["type"], "text");
}
