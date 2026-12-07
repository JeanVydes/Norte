//! One aspect of the mapping, with the cases that pin it.

use super::shared::*;
use norte_core::*;
use norte_http::Quirks;
use serde_json::json;

#[test]
fn output_schema_becomes_a_response_format() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.output_schema = Some(serde_json::json!({ "type": "object" }));
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["response_format"]["type"], "json_schema");
    assert_eq!(body["response_format"]["json_schema"]["strict"], true);
}

#[test]
fn function_tools_are_wrapped() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["function"]["name"], "lookup");
    assert_eq!(body["tools"][0]["function"]["strict"], false);
}

#[test]
fn every_reasoning_effort_maps_to_its_wire_name() {
    for (effort, name) in [
        (ReasoningEffort::Minimal, "minimal"),
        (ReasoningEffort::Low, "low"),
        (ReasoningEffort::Medium, "medium"),
        (ReasoningEffort::High, "high"),
        (ReasoningEffort::XHigh, "xhigh"),
        (ReasoningEffort::Max, "max"),
    ] {
        let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
        request.reasoning = ReasoningRequest::Effort(effort);
        let body = build(
            &model().expect("model"),
            &continuity().expect("continuity"),
            &Quirks::new(),
            &request,
        )
        .expect("build");
        assert_eq!(body["reasoning_effort"], name);
    }
}

#[test]
fn turning_reasoning_off_maps_to_the_none_effort() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");

    assert_eq!(body["reasoning_effort"], "none");
}

#[test]
fn a_provider_tool_is_a_typed_error_on_the_chat_wire() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderExecuted,
        parameters: json!({ "type": "object" }),
        declaration: Some(json!({ "type": "web_search" })),
    }];
    let error = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect_err("error");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn a_tool_choice_is_spelled_for_this_wire() {
    let tool = ToolSpec {
        name: ToolName::new("lookup").expect("tool"),
        description: "Look up a value".to_owned(),
        kind: ToolKind::Function,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    };
    for (choice, expected) in [
        (ToolChoice::Auto, json!("auto")),
        (ToolChoice::None, json!("none")),
        (ToolChoice::Required, json!("required")),
    ] {
        let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
        request.tools = vec![tool.clone()];
        request.params.tool_choice = Some(choice);
        let body = build(
            &model().expect("model"),
            &continuity().expect("continuity"),
            &Quirks::new(),
            &request,
        )
        .expect("build");
        assert_eq!(body["tool_choice"], expected);
    }

    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.tools = vec![tool];
    request.params.tool_choice = Some(ToolChoice::Tool(ToolName::new("lookup").expect("name")));
    request.params.disable_parallel_tool_use = Some(true);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["tool_choice"]["type"], "function");
    assert_eq!(body["tool_choice"]["function"]["name"], "lookup");
    assert_eq!(body["parallel_tool_calls"], false);
}

#[test]
fn forcing_a_tool_that_was_not_declared_is_a_typed_error() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.tool_choice = Some(ToolChoice::Tool(ToolName::new("ghost").expect("name")));
    let error = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect_err("refused");
    assert!(matches!(error, Error::Capability { .. }), "{error}");
}

#[test]
fn vendor_extras_are_spliced_into_the_body() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.extensions.insert(
        "openai.chat:metadata".parse().expect("extension key"),
        serde_json::json!({ "trace": "x" }),
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["metadata"]["trace"], "x");
}

#[test]
fn a_vendor_extra_may_not_override_adapter_state() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.extensions.insert(
        "openai.chat:model".parse().expect("extension key"),
        serde_json::json!("other"),
    );
    let error = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect_err("collision");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn logprobs_ask_for_probabilities_and_a_count() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.logprobs = Some(5);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["logprobs"], true);
    assert_eq!(body["top_logprobs"], 5);
}

#[test]
fn a_zero_count_asks_for_the_chosen_token_only() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.logprobs = Some(0);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["logprobs"], true);
    assert!(
        body.get("top_logprobs").is_none(),
        "a zero count needs no top list"
    );
}

#[test]
fn logprobs_stay_off_the_wire_when_unset() {
    let request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert!(body.get("logprobs").is_none());
    assert!(body.get("top_logprobs").is_none());
}
