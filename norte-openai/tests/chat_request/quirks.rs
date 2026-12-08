//! What each quirk changes in a request body, and what it refuses.

use super::shared::*;
use norte_core::*;
use norte_http::{MaxTokensField, Quirk, Quirks, ThinkingControl, ToolArgumentsFormat};
use serde_json::json;

/// A quirks set with one quirk in it.
fn only(quirk: Quirk) -> Quirks {
    [quirk].into_iter().collect()
}

#[test]
fn the_output_limit_moves_to_the_field_the_wire_names() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.max_output_tokens = Some(64);

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["max_tokens"], 64);

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::MaxTokensField(MaxTokensField::MaxCompletionTokens)),
        &request,
    )
    .expect("build");
    assert_eq!(body["max_completion_tokens"], 64);
    assert!(body.get("max_tokens").is_none());
}

#[test]
fn a_renamed_effort_is_written_under_its_wire_name() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::High);

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::ReasoningEffortMap(
            [("high".to_owned(), "deep".to_owned())]
                .into_iter()
                .collect(),
        )),
        &request,
    )
    .expect("build");
    assert_eq!(body["reasoning_effort"], "deep");
}

#[test]
fn the_thinking_object_is_written_beside_the_effort() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::High);

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::ThinkingControl(ThinkingControl::ReasoningSplit)),
        &request,
    )
    .expect("build");
    assert_eq!(body["reasoning_split"], true);
    assert_eq!(body["reasoning_effort"], "high");
}

#[test]
fn a_wire_with_no_thinking_field_drops_the_effort() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::High);

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::ThinkingControl(ThinkingControl::None)),
        &request,
    )
    .expect("build");
    assert!(body.get("reasoning_effort").is_none());
}

#[test]
fn a_budget_becomes_the_thinking_object_and_no_effort() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Budget(2048);

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::ThinkingControl(ThinkingControl::Budget)),
        &request,
    )
    .expect("build");
    assert_eq!(body["thinking"]["budget_tokens"], 2048);
    assert!(body.get("reasoning_effort").is_none());
}

#[test]
fn seed_and_stop_are_omitted_when_the_wire_has_none() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.params.seed = Some(7);
    request.params.stop_sequences = vec!["END".to_owned()];

    let quirks: Quirks = [Quirk::NoSeed, Quirk::NoStopSequences]
        .into_iter()
        .collect();
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &quirks,
        &request,
    )
    .expect("build");
    assert!(body.get("seed").is_none());
    assert!(body.get("stop").is_none());
}

#[test]
fn an_empty_assistant_turn_keeps_an_empty_content_when_the_wire_requires_it() {
    let call = CallId::new();
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id: call,
            name: "lookup".parse().expect("tool"),
            arguments: json!({}),
            continuity: None,
        })],
    );
    let request = ModelRequest::new(model().expect("model"), vec![assistant]);

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["content"], json!(null));

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::AssistantContentRequired),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][0]["content"], json!(""));
}

#[test]
fn a_tool_result_carries_the_tool_name_when_the_wire_requires_it() {
    let call = CallId::new();
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id: call,
            name: "lookup".parse().expect("tool"),
            arguments: json!({}),
            continuity: None,
        })],
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![
            assistant,
            Message::tool(vec![ToolResultPart::text(call, "42")]),
        ],
    );

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::ToolResultNameRequired),
        &request,
    )
    .expect("build");
    assert_eq!(body["messages"][1]["name"], "lookup");
}

#[test]
fn a_named_field_writes_its_disabled_value_when_thinking_is_off() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let control = Quirk::ThinkingControl(ThinkingControl::Field {
        name: "enable_thinking".to_owned(),
        enabled: "true".to_owned(),
        disabled: Some("false".to_owned()),
    });
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(control),
        &request,
    )
    .expect("build");
    assert_eq!(body["enable_thinking"], "false");
}

#[test]
fn a_named_field_without_a_disabled_value_is_omitted() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let control = Quirk::ThinkingControl(ThinkingControl::Field {
        name: "enable_thinking".to_owned(),
        enabled: "true".to_owned(),
        disabled: None,
    });
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(control),
        &request,
    )
    .expect("build");
    assert!(body.get("enable_thinking").is_none());
}

#[test]
fn a_split_flag_is_false_when_thinking_is_off() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::ThinkingControl(ThinkingControl::ReasoningSplit)),
        &request,
    )
    .expect("build");
    assert_eq!(body["reasoning_split"], false);
}

#[test]
fn tool_arguments_are_an_object_when_the_wire_takes_one() {
    let assistant = Message::new(
        Role::Assistant,
        vec![Part::ToolCall(ToolCallPart {
            call_id: CallId::new(),
            name: "lookup".parse().expect("tool"),
            arguments: json!({ "q": 1 }),
            continuity: None,
        })],
    );
    let request = ModelRequest::new(model().expect("model"), vec![assistant]);

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &Quirks::new(),
        &request,
    )
    .expect("build");
    assert_eq!(
        body["messages"][0]["tool_calls"][0]["function"]["arguments"],
        "{\"q\":1}"
    );

    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::ToolCallArgumentsFormat(
            ToolArgumentsFormat::JsonObject,
        )),
        &request,
    )
    .expect("build");
    assert_eq!(
        body["messages"][0]["tool_calls"][0]["function"]["arguments"],
        json!({ "q": 1 })
    );
}

#[test]
fn inline_media_is_refused_when_the_wire_takes_only_references() {
    let media = MediaPart::new(
        MediaKind::Image,
        MediaSource::Inline(vec![1, 2, 3]),
        MimeType::new("image/png").expect("mime"),
    );
    let request = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(Role::User, vec![Part::Media(media)])],
    );
    let error = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::MediaByReference),
        &request,
    )
    .expect_err("refused");
    assert!(error.to_string().contains("by reference"), "{error}");
}
