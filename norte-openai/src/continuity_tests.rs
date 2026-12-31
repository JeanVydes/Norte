use norte_core::{CallId, Role, ToolCallPart, ToolResultPart};

use super::*;

fn model_ref(provider: &str, model: &str) -> ModelRef {
    ModelRef::new(
        provider.parse().expect("provider"),
        model.parse().expect("model"),
    )
}

fn continuity() -> OpenAiContinuity {
    OpenAiContinuity::new(
        WireFamily::new(crate::WIRE_RESPONSES).expect("family"),
        model_ref("openai", "gpt-5"),
    )
}

fn token(provider: &str, model: &str) -> ContinuityToken {
    ContinuityToken::new(
        WireFamily::new(crate::WIRE_RESPONSES).expect("family"),
        ContinuityScope::Exact(model_ref(provider, model)),
        1,
        b"opaque".to_vec(),
    )
}

#[test]
fn an_exact_token_replays_for_its_own_model() {
    let decision = continuity().replay(
        &model_ref("openai", "gpt-5"),
        &[],
        &token("openai", "gpt-5"),
    );
    assert_eq!(decision, ReplayDecision::Replay);
}

#[test]
fn a_non_replayable_token_outside_a_tool_loop_is_dropped() {
    let decision = continuity().replay(
        &model_ref("openai", "gpt-5-mini"),
        &[Message::user("hello")],
        &token("openai", "gpt-5"),
    );
    assert_eq!(decision, ReplayDecision::Drop);
}

#[test]
fn a_result_without_its_call_blocks_instead_of_dropping_tokens() {
    // The call the result answers is not in the history, so the vendor
    // would see a result it cannot place: refuse rather than drop.
    let history = vec![Message::tool(vec![ToolResultPart::text(
        CallId::new(),
        "ok",
    )])];
    let decision = continuity().replay(
        &model_ref("openai", "gpt-5-mini"),
        &history,
        &token("openai", "gpt-5"),
    );
    assert!(matches!(decision, ReplayDecision::Block(_)));
}

#[test]
fn a_finished_tool_turn_drops_instead_of_blocking() {
    // A committed turn: the call and its result are both present, the model
    // answered, and the session was resumed. Nothing is owed, so a stale
    // token is dropped rather than blocking the whole resume.
    let call = CallId::new();
    let history = vec![
        Message::user("read a.txt"),
        Message::new(
            Role::Assistant,
            vec![Part::ToolCall(ToolCallPart {
                call_id: call,
                name: "read".parse().expect("tool name"),
                arguments: serde_json::json!({ "path": "a.txt" }),
                continuity: None,
            })],
        ),
        Message::tool(vec![ToolResultPart::text(call, "contents")]),
        Message::assistant("done"),
    ];
    let decision = continuity().replay(
        &model_ref("openai", "gpt-5-mini"),
        &history,
        &token("openai", "gpt-5"),
    );
    assert_eq!(decision, ReplayDecision::Drop);
}

#[test]
fn foreign_family_or_schema_blocks_mid_tool_loop() {
    let model = model_ref("openai", "gpt-5");
    let open = vec![Message::tool(vec![ToolResultPart::text(
        CallId::new(),
        "ok",
    )])];
    let bad_fam = ContinuityToken::new(
        WireFamily::new("other.wire").expect("f"),
        ContinuityScope::Exact(model.clone()),
        SCHEMA_VERSION,
        b"x".to_vec(),
    );
    let bad_ver = ContinuityToken::new(
        WireFamily::new(crate::WIRE_RESPONSES).expect("f"),
        ContinuityScope::Exact(model.clone()),
        SCHEMA_VERSION + 1,
        b"x".to_vec(),
    );
    for tok in [&bad_fam, &bad_ver] {
        assert_eq!(
            continuity().replay(&model, &[Message::user("hi")], tok),
            ReplayDecision::Drop
        );
        assert!(matches!(
            continuity().replay(&model, &open, tok),
            ReplayDecision::Block(_)
        ));
    }
}
