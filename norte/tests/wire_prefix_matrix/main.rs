//! Deterministic 5-wire matrix covering prefix preservation, cache boundaries,
//! cache keys, recursive continuity, quirks, and negative controls.

mod fixtures;

use fixtures::{
    Res, anthropic_messages, bedrock_converse, encode_bytes, fixture_messages, gemini_generate,
    make_request, openai_chat, openai_responses,
};
use norte::anthropic::{AnthropicContinuity, WIRE_MESSAGES};
use norte::http::{GenerationWire, Quirk, Quirks};
use norte::openai::WIRE_RESPONSES;
use norte::{
    CallId, ContinuityScope, ContinuityToken, Message, Model, ModelRef, Part, ReasoningPart,
    ReasoningVisibility, Role, ToolResultPart, VendorExtensionKey, WireFamily,
};
use serde_json::{Value, json};

fn assert_wire_roundtrip<W: GenerationWire>(
    name: &str,
    wire: &W,
    model: ModelRef,
    seq_key: &str,
    history: &[Message],
    restored: &[Message],
) -> Res<()> {
    let no_quirks = Quirks::new();
    let req1 = make_request(model.clone(), history.to_vec(), vec![2, 6])?;
    let req1_restored = make_request(model.clone(), restored.to_vec(), vec![2, 6])?;
    let (bytes1, body1) = encode_bytes(wire, &req1, &no_quirks)?;
    let (bytes1_r, body1_r) = encode_bytes(wire, &req1_restored, &no_quirks)?;
    assert_eq!(bytes1, bytes1_r, "{name}: restored wire bytes drifted");
    assert_eq!(body1, body1_r, "{name}: restored structural body drifted");

    let mut extended = restored.to_vec();
    extended.push(Message::user("Next turn"));
    let req2 = make_request(model.clone(), extended, vec![2, 6])?;
    let (_, body2) = encode_bytes(wire, &req2, &no_quirks)?;
    let seq1 = body1
        .get(seq_key)
        .and_then(Value::as_array)
        .ok_or("missing seq1")?;
    let seq2 = body2
        .get(seq_key)
        .and_then(Value::as_array)
        .ok_or("missing seq2")?;
    assert!(
        seq2.len() > seq1.len(),
        "{name}: append should grow {seq_key}"
    );
    for (left, right) in seq1.iter().zip(seq2.iter()) {
        assert_eq!(
            serde_json::to_vec(left)?,
            serde_json::to_vec(right)?,
            "{name}: prefix item mutated on append"
        );
    }

    let mut mutated = restored.to_vec();
    if let Some(first) = mutated.first_mut() {
        *first = Message::system("Modified instruction.");
    }
    let req_neg = make_request(model, mutated, vec![2, 6])?;
    let (bytes_neg, _) = encode_bytes(wire, &req_neg, &no_quirks)?;
    assert_ne!(
        bytes1, bytes_neg,
        "{name}: negative control must alter bytes"
    );
    Ok(())
}

#[test]
fn all_five_wires_preserve_bytes_across_roundtrip_append_and_negative_controls() -> Res<()> {
    let call_id = CallId::new();
    let history = fixture_messages(call_id)?;
    let persisted = serde_json::to_vec(&history)?;
    let restored: Vec<Message> = serde_json::from_slice(&persisted)?;
    assert_eq!(history, restored);

    let chat = openai_chat()?;
    assert_wire_roundtrip(
        "openai.chat",
        &chat,
        chat.reference().clone(),
        "messages",
        &history,
        &restored,
    )?;
    let responses = openai_responses()?;
    assert_wire_roundtrip(
        "openai.responses",
        &responses,
        responses.reference().clone(),
        "input",
        &history,
        &restored,
    )?;
    let anthropic = anthropic_messages()?;
    assert_wire_roundtrip(
        "anthropic.messages",
        &anthropic,
        anthropic.reference().clone(),
        "messages",
        &history,
        &restored,
    )?;
    let gemini = gemini_generate()?;
    assert_wire_roundtrip(
        "google.gemini",
        &gemini,
        gemini.reference().clone(),
        "contents",
        &history,
        &restored,
    )?;
    let bedrock = bedrock_converse()?;
    assert_wire_roundtrip(
        "bedrock.converse",
        &bedrock,
        bedrock.reference().clone(),
        "messages",
        &history,
        &restored,
    )?;
    Ok(())
}

#[test]
fn openai_and_anthropic_cache_keys_and_boundaries_match_wire_rules() -> Res<()> {
    let history = fixture_messages(CallId::new())?;
    let no_quirks = Quirks::new();

    let chat = openai_chat()?;
    let req_chat = make_request(chat.reference().clone(), history.clone(), vec![2, 6])?;
    let (_, body_chat) = encode_bytes(&chat, &req_chat, &no_quirks)?;
    assert_eq!(
        body_chat["prompt_cache_key"],
        "north:conv:00000000-0000-0000-0000-000000000001"
    );
    let no_key: Quirks = [Quirk::NoPromptCacheKey].into_iter().collect();
    let (_, body_chat_nk) = encode_bytes(&chat, &req_chat, &no_key)?;
    assert!(body_chat_nk.get("prompt_cache_key").is_none());

    let responses = openai_responses()?;
    let req_resp = make_request(responses.reference().clone(), history.clone(), vec![2, 6])?;
    let (_, body_resp) = encode_bytes(&responses, &req_resp, &no_quirks)?;
    let input = body_resp["input"].as_array().ok_or("input")?;
    assert!(
        input[0]["content"][0]
            .get("prompt_cache_breakpoint")
            .is_none()
    );
    let last_item = input.last().ok_or("last")?;
    assert_eq!(
        last_item["content"][0]["prompt_cache_breakpoint"]["mode"],
        "explicit"
    );

    let anthropic = anthropic_messages()?;
    let mut req_anth = make_request(
        anthropic.reference().clone(),
        history,
        vec![1, 2, 3, 4, 5, 6],
    )?;
    let ttl_key: VendorExtensionKey = "anthropic.messages:cache_control_ttl".parse()?;
    req_anth.extensions.insert(ttl_key, json!("1h"));
    let (_, body_anth) = encode_bytes(&anthropic, &req_anth, &no_quirks)?;
    assert!(body_anth.get("cache_control_ttl").is_none());
    let mut bp_count = 0_usize;
    for arr_key in ["system", "messages"] {
        if let Some(arr) = body_anth[arr_key].as_array() {
            for item in arr {
                if item.get("cache_control").is_some() {
                    bp_count += 1;
                }
                if let Some(content) = item.get("content").and_then(Value::as_array) {
                    bp_count += content
                        .iter()
                        .filter(|b| b.get("cache_control").is_some())
                        .count();
                }
            }
        }
    }
    assert!(
        bp_count <= 4,
        "anthropic exceeded 4 breakpoints: {bp_count}"
    );
    Ok(())
}

#[test]
fn gemini_bedrock_anthropic_and_nested_continuity_invariants_hold() -> Res<()> {
    let call_id = CallId::new();
    let history = fixture_messages(call_id)?;
    let no_quirks = Quirks::new();

    let anthropic = anthropic_messages()?;
    let foreign = ContinuityToken::new(
        WireFamily::new(WIRE_RESPONSES)?,
        ContinuityScope::Any,
        1,
        b"{}".to_vec(),
    );
    let anth_cont = AnthropicContinuity::new(
        WireFamily::new(WIRE_MESSAGES)?,
        anthropic.reference().clone(),
    );
    assert!(anth_cont.decode(&foreign).is_err());

    let gemini = gemini_generate()?;
    let req_gem = make_request(gemini.reference().clone(), history, vec![])?;
    let (_, body_gem) = encode_bytes(&gemini, &req_gem, &no_quirks)?;
    let serialized_gem = body_gem.to_string();
    assert!(serialized_gem.contains("\"name\":\"read_file\""));
    assert!(!serialized_gem.contains(&call_id.to_string()));

    let bedrock = bedrock_converse()?;
    let req_bed = make_request(
        bedrock.reference().clone(),
        vec![Message::new(Role::System, vec![]), Message::user("hi")],
        vec![1, 2],
    )?;
    let (_, body_bed) = encode_bytes(&bedrock, &req_bed, &no_quirks)?;
    assert!(body_bed.get("system").is_none());

    let nested_token = ContinuityToken::new(
        WireFamily::new(WIRE_MESSAGES)?,
        ContinuityScope::Any,
        1,
        b"{\"type\":\"thinking\"}".to_vec(),
    );
    let nested_msg = Message::tool(vec![ToolResultPart {
        call_id,
        parts: vec![Part::Reasoning(ReasoningPart {
            visibility: ReasoningVisibility::Full,
            text: "thought".to_owned(),
            continuity: Some(nested_token),
        })],
        structured: None,
        is_error: false,
    }]);
    assert!(nested_msg.has_continuity());
    let mut visited_parts = 0_usize;
    let mut seen_tokens = 0_usize;
    nested_msg.try_visit_continuity(64, 1024, &mut visited_parts, &mut |_| {
        seen_tokens += 1;
        Ok(())
    })?;
    assert_eq!(seen_tokens, 1);
    assert!(!nested_msg.without_continuity().has_continuity());
    Ok(())
}
