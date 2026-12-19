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
    let adapter = norte_openai::OpenAiChat::new(
        norte_http::ServiceBinding::builder(profile_with(&quirks(replay))?)
            .build()?
            .bind_reference(model)?,
        norte_core::GenerationCapabilities::default(),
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
