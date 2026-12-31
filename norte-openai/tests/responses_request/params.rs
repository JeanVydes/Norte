use super::shared::*;
use norte_core::{
    Error, Message, ModelRequest, ReasoningEffort, ReasoningRequest, ToolChoice, ToolKind,
    ToolName, ToolSpec,
};
use serde_json::json;

#[test]
fn a_provider_tool_without_a_declaration_is_a_typed_error() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.tools = vec![ToolSpec {
        name: ToolName::new("web_search").expect("tool"),
        description: "provider tool".to_owned(),
        kind: ToolKind::ProviderExecuted,
        parameters: serde_json::json!({ "type": "object" }),
        declaration: None,
    }];
    let error = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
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
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.tools = vec![tool];
    request.params.tool_choice = Some(ToolChoice::Tool(ToolName::new("lookup").expect("name")));
    request.params.disable_parallel_tool_use = Some(true);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    // Responses tags the function directly, without the nested `function`.
    assert_eq!(
        body["tool_choice"],
        json!({ "type": "function", "name": "lookup" })
    );
    assert_eq!(body["parallel_tool_calls"], false);

    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.tool_choice = Some(ToolChoice::Auto);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["tool_choice"], "auto");
}

#[test]
fn vendor_extras_are_spliced_into_the_body() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.extensions.insert(
        "openai.responses:metadata".parse().expect("extension key"),
        serde_json::json!({ "trace": "x" }),
    );
    request.extensions.insert(
        "google.gemini:safetySettings"
            .parse()
            .expect("extension key"),
        serde_json::json!([]),
    );
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["metadata"]["trace"], "x");
    assert!(body.get("safetySettings").is_none());
}

#[test]
fn a_vendor_extra_may_not_override_adapter_state() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.extensions.insert(
        "openai.responses:model".parse().expect("extension key"),
        serde_json::json!("other"),
    );
    let error = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect_err("collision");
    assert!(matches!(error, Error::Capability { .. }));
}

#[test]
fn logprobs_add_the_include_marker_and_the_count() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.logprobs = Some(3);
    request.reasoning = ReasoningRequest::Disabled;
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["top_logprobs"], 3);
    assert_eq!(body["include"], json!(["message.output_text.logprobs"]));
}

#[test]
fn logprobs_join_the_reasoning_include_list() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.logprobs = Some(0);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::Low);
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert_eq!(body["top_logprobs"], 0);
    assert_eq!(
        body["include"],
        json!([
            "reasoning.encrypted_content",
            "message.output_text.logprobs"
        ])
    );
}

#[test]
fn logprobs_leave_the_request_untouched_when_unset() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &request,
    )
    .expect("build");
    assert!(body.get("top_logprobs").is_none());
    assert!(body.get("include").is_none());
}
