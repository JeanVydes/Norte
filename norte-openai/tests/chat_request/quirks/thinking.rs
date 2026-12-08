use crate::shared::*;
use norte_core::*;
use norte_http::{FieldValue, Quirk, Quirks, ThinkingControl};
use serde_json::json;

/// A quirks set with one quirk in it.
fn only(quirk: Quirk) -> Quirks {
    [quirk].into_iter().collect()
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
fn a_replacing_field_drops_the_effort() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Effort(ReasoningEffort::High);
    let control = Quirk::ThinkingControl(ThinkingControl::Field {
        name: "thinking".to_owned(),
        enabled: FieldValue::Flag(true),
        disabled: Some(FieldValue::Flag(false)),
        replaces_effort: true,
    });
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(control),
        &request,
    )
    .expect("build");
    assert_eq!(body["thinking"], json!(true));
    assert!(body.get("reasoning_effort").is_none());
}

#[test]
fn automatic_writes_no_thinking_control() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Automatic;
    for control in [
        ThinkingControl::ReasoningSplit,
        ThinkingControl::ReasoningObject,
        ThinkingControl::Field {
            name: "thinking".to_owned(),
            enabled: FieldValue::Flag(true),
            disabled: None,
            replaces_effort: false,
        },
    ] {
        let body = build(
            &model().expect("model"),
            &continuity().expect("continuity"),
            &only(Quirk::ThinkingControl(control)),
            &request,
        )
        .expect("build");
        assert!(
            body.get("reasoning_split").is_none()
                && body.get("reasoning").is_none()
                && body.get("thinking").is_none(),
            "automatic leaves the decision to the model: {body}"
        );
    }
}

#[test]
fn a_disabled_budget_is_the_zero_budget() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(Quirk::ThinkingControl(ThinkingControl::Budget)),
        &request,
    )
    .expect("build");
    assert_eq!(body["thinking"]["budget_tokens"], 0);
}

#[test]
fn a_named_field_writes_its_disabled_value_when_thinking_is_off() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let control = Quirk::ThinkingControl(ThinkingControl::Field {
        name: "enable_thinking".to_owned(),
        enabled: FieldValue::Flag(true),
        disabled: Some(FieldValue::Flag(false)),
        replaces_effort: false,
    });
    let body = build(
        &model().expect("model"),
        &continuity().expect("continuity"),
        &only(control),
        &request,
    )
    .expect("build");
    assert_eq!(body["enable_thinking"], json!(false));
}

#[test]
fn a_named_field_without_a_disabled_value_is_omitted() {
    let mut request = ModelRequest::new(model().expect("model"), vec![Message::user("hi")]);
    request.reasoning = ReasoningRequest::Disabled;
    let control = Quirk::ThinkingControl(ThinkingControl::Field {
        name: "enable_thinking".to_owned(),
        enabled: FieldValue::Text("true".to_owned()),
        disabled: None,
        replaces_effort: false,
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
