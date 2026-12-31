//! When a wire replays its reasoning, and what it sends back.
//!
//! The policy is per message: a turn that needs its reasoning back sends it,
//! and a turn that does not, does not, whatever the rest of the conversation
//! did. What is sent is the shape the wire reads, so a text format sends text
//! and a structured one sends the vendor blocks.

use norte_core::{
    CallId, ContinuityScope, ContinuityToken, Message, ModelRef, ModelRequest, Part, ReasoningPart,
    ReasoningVisibility, Role, WireFamily,
};
use norte_http::{GenerationWire, Quirk, Quirks, ReasoningFormat, ReasoningReplay};
use serde_json::{Value, json};

use super::shared::*;

fn quirks(replay: ReasoningReplay) -> Quirks {
    [
        Quirk::ReasoningFormat(ReasoningFormat::Field {
            name: "reasoning_content".to_owned(),
        }),
        Quirk::ReasoningReplay(replay),
    ]
    .into_iter()
    .collect()
}

/// An assistant message with one reasoning part and its text.
fn assistant(reasoning: &str, with_call: bool) -> norte_core::Result<Message> {
    let mut parts = vec![
        Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Full,
            text: reasoning.to_owned(),
            continuity: None,
        }),
        Part::text("answer"),
    ];
    if with_call {
        parts.push(Part::ToolCall(norte_core::ToolCallPart {
            call_id: CallId::new(),
            name: "read".parse()?,
            arguments: json!({}),
            continuity: None,
        }));
    }
    Ok(Message::new(Role::Assistant, parts))
}

fn body_of(replay: ReasoningReplay, messages: Vec<Message>) -> norte_core::Result<Value> {
    let model = model()?;
    let request = ModelRequest::new(model.clone(), messages);
    let caps = norte_core::GenerationCapabilities::builder()
        .reasoning(
            norte_core::Reasoning::builder()
                .supported(true)
                .can_disable(true)
                .build()?,
        )
        .build()?;
    let adapter = norte_openai::OpenAiChat::new(
        norte_http::ServiceBinding::builder(profile_with(&quirks(replay))?)
            .build()?
            .bind_reference(model)?,
        caps,
    )?;
    adapter.request_body(&request)
}

#[test]
fn never_replays_no_reasoning() {
    let body = body_of(
        ReasoningReplay::Never,
        vec![assistant("why", true).expect("turn")],
    )
    .expect("body");
    assert!(body["messages"][0].get("reasoning_content").is_none());
}

#[test]
fn tool_call_turns_replays_only_the_message_that_called_a_tool() {
    let body = body_of(
        ReasoningReplay::ToolCallTurns,
        vec![
            assistant("plain", false).expect("turn"),
            assistant("called", true).expect("turn"),
            Message::user("continue"),
        ],
    )
    .expect("body");
    // The plain turn keeps nothing, even though another turn called a tool.
    assert!(body["messages"][0].get("reasoning_content").is_none());
    assert_eq!(body["messages"][1]["reasoning_content"], "called");
}

#[test]
fn all_assistant_turns_replays_every_assistant_message() {
    let body = body_of(
        ReasoningReplay::AllAssistantTurns,
        vec![
            assistant("first", false).expect("turn"),
            assistant("second", false).expect("turn"),
        ],
    )
    .expect("body");
    assert_eq!(body["messages"][0]["reasoning_content"], "first");
    assert_eq!(body["messages"][1]["reasoning_content"], "second");
}

#[test]
fn a_token_from_another_model_is_not_replayed() {
    // A different model, and a token scoped to the first one.
    let other = ModelRef::new(
        "openai".parse().expect("provider"),
        "gpt-5".parse().expect("model"),
    );
    let token = ContinuityToken::new(
        WireFamily::new(WIRE_CHAT).expect("family"),
        ContinuityScope::Exact(model().expect("model")),
        1,
        b"{}".to_vec(),
    );
    let continuity = continuity().expect("continuity");
    let decision = norte_core::ContinuityAdapter::replay(&continuity, &other, &[], &token);
    assert_ne!(
        decision,
        norte_core::ReplayDecision::Replay,
        "another model's material is not compatible, whatever the replay policy"
    );
}

#[test]
fn field_replay_excludes_summary_foreign_origin_and_disabled_requests() {
    let summary_msg = Message::new(
        Role::Assistant,
        vec![
            Part::Reasoning(ReasoningPart {
                visibility: ReasoningVisibility::Summary,
                text: "provider summary".to_owned(),
                continuity: None,
            }),
            Part::text("answer"),
        ],
    );
    let body = body_of(ReasoningReplay::AllAssistantTurns, vec![summary_msg]).expect("body");
    assert!(body["messages"][0].get("reasoning_content").is_none());

    let mut foreign_msg = assistant("foreign cot", false).expect("turn");
    foreign_msg.origin = Some(norte_core::MessageOrigin::new(
        ModelRef::new(
            "deepseek".parse().expect("provider"),
            "deepseek-r1".parse().expect("model"),
        ),
        norte_core::GenerationId::new(),
        norte_core::FinishReason::Stop,
        norte_core::Usage::default(),
        norte_core::MessageStatus::Complete,
    ));
    let body = body_of(ReasoningReplay::AllAssistantTurns, vec![foreign_msg]).expect("body");
    assert!(body["messages"][0].get("reasoning_content").is_none());

    let model = model().expect("model");
    let mut disabled = ModelRequest::new(
        model.clone(),
        vec![assistant("same model cot", true).expect("turn")],
    );
    disabled.reasoning = norte_core::ReasoningRequest::Disabled;
    let adapter = norte_openai::OpenAiChat::new(
        norte_http::ServiceBinding::builder(
            profile_with(&quirks(ReasoningReplay::AllAssistantTurns)).expect("profile"),
        )
        .build()
        .expect("build")
        .bind_reference(model)
        .expect("bind"),
        norte_core::GenerationCapabilities::default(),
    )
    .expect("adapter");
    let body = adapter.request_body(&disabled).expect("body");
    assert!(body["messages"][0].get("reasoning_content").is_none());
}

#[test]
fn structured_replay_drops_foreign_token_outside_loop_and_blocks_mid_loop() {
    let q: Quirks = [
        Quirk::ReasoningFormat(ReasoningFormat::Structured {
            field: "reasoning_details".to_owned(),
        }),
        Quirk::ReasoningReplay(ReasoningReplay::AllAssistantTurns),
    ]
    .into_iter()
    .collect();
    let other = ModelRef::new(
        "openai".parse().expect("provider"),
        "other-model".parse().expect("model"),
    );
    let foreign = ContinuityToken::new(
        WireFamily::new(WIRE_CHAT).expect("family"),
        ContinuityScope::Exact(other),
        1,
        br#"{"type":"reasoning.encrypted","data":"opaque"}"#.to_vec(),
    );
    let caps = norte_core::GenerationCapabilities::builder()
        .reasoning(
            norte_core::Reasoning::builder()
                .supported(true)
                .can_disable(true)
                .build()
                .expect("caps"),
        )
        .build()
        .expect("caps");
    let adapter = norte_openai::OpenAiChat::new(
        norte_http::ServiceBinding::builder(profile_with(&q).expect("profile"))
            .build()
            .expect("build")
            .bind_reference(model().expect("model"))
            .expect("bind"),
        caps,
    )
    .expect("adapter");
    let ok_req = ModelRequest::new(
        model().expect("model"),
        vec![
            Message::new(
                Role::Assistant,
                vec![
                    Part::Reasoning(ReasoningPart {
                        visibility: ReasoningVisibility::Redacted,
                        text: String::new(),
                        continuity: Some(foreign.clone()),
                    }),
                    Part::text("ok"),
                ],
            ),
            Message::user("next"),
        ],
    );
    let body = adapter.request_body(&ok_req).expect("drop outside loop");
    assert!(body["messages"][0].get("reasoning_details").is_none());

    let blocked_req = ModelRequest::new(
        model().expect("model"),
        vec![Message::new(
            Role::Assistant,
            vec![
                Part::Reasoning(ReasoningPart {
                    visibility: ReasoningVisibility::Redacted,
                    text: String::new(),
                    continuity: Some(foreign),
                }),
                Part::ToolCall(norte_core::ToolCallPart {
                    call_id: CallId::new(),
                    name: "read".parse().expect("tool"),
                    arguments: json!({}),
                    continuity: None,
                }),
            ],
        )],
    );
    let err = adapter
        .request_body(&blocked_req)
        .expect_err("mid-loop block");
    assert!(matches!(err, norte_core::Error::ContinuityBlocked(_)));
}
