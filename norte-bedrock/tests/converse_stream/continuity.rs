//! The continuity in the final request: what the policy refuses never comes
//! back in the JSON the encoder builds.
//!
//! Checking [`ContinuityAdapter::replay`] alone is not enough: a decision can
//! be right and the encoder still write the token, or write the visible text
//! beside the block that already carries it. So each case decodes a fixture,
//! folds the continuity, builds the request a host would build, and reads the
//! exact body.

use super::shared::*;

/// The body of a request whose assistant turn is `parts`, after one user turn.
fn request_with(parts: Vec<Part>) -> Result<serde_json::Value> {
    let history = vec![
        Message::user("what is in Cargo.toml?"),
        Message::new(Role::Assistant, parts),
    ];
    body(&ModelRequest::new(adapter()?.reference().clone(), history))
}

/// The signed reasoning block of the reasoning fixtures.
async fn signed() -> Result<ReasoningPart> {
    reasoning_block(&[
        frames::REASONING_TEXT,
        frames::REASONING_SIGNATURE,
        frames::REASONING_STOP,
        frames::STOP_END_TURN,
    ])
    .await
}

#[tokio::test]
async fn a_replayed_block_is_the_original_and_not_its_text() -> Result<()> {
    let reasoning = signed().await?;
    let body = request_with(vec![Part::Reasoning(reasoning)])?;
    let content = &body["messages"][1]["content"];
    assert_eq!(content.as_array().map(Vec::len), Some(1), "{body}");
    assert_eq!(
        content[0]["reasoningContent"]["reasoningText"]["text"],
        "Analyzing the request..."
    );
    assert_eq!(
        content[0]["reasoningContent"]["reasoningText"]["signature"],
        "opaque_signature"
    );
    Ok(())
}

#[tokio::test]
async fn a_token_of_another_wire_is_dropped_from_the_request() -> Result<()> {
    let mut reasoning = signed().await?;
    let token = reasoning
        .continuity
        .clone()
        .ok_or_else(|| Error::Codec("no token".to_owned()))?;
    reasoning.continuity = Some(norte_core::ContinuityToken::new(
        norte_core::WireFamily::new("openai.responses")?,
        token.scope.clone(),
        token.schema_version,
        token.payload().to_vec(),
    ));
    let body = request_with(vec![Part::Reasoning(reasoning)])?;
    let content = &body["messages"][1]["content"];
    assert!(
        !content.to_string().contains("reasoningContent"),
        "another wire's token is not this wire's block: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn a_token_of_another_model_is_dropped_from_the_request() -> Result<()> {
    let mut reasoning = signed().await?;
    let token = reasoning
        .continuity
        .clone()
        .ok_or_else(|| Error::Codec("no token".to_owned()))?;
    let other = norte_core::ModelRef::new("bedrock".parse()?, "another.model-v1:0".parse()?);
    reasoning.continuity = Some(norte_core::ContinuityToken::new(
        token.family.clone(),
        norte_core::ContinuityScope::Exact(other),
        token.schema_version,
        token.payload().to_vec(),
    ));
    let body = request_with(vec![Part::Reasoning(reasoning)])?;
    assert!(
        !body["messages"][1]["content"]
            .to_string()
            .contains("reasoningContent"),
        "a signature of another model is not replayed: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn a_reasoning_part_without_a_token_is_not_sent() -> Result<()> {
    let body = request_with(vec![Part::Reasoning(ReasoningPart {
        visibility: ReasoningVisibility::Full,
        text: "plain reasoning".to_owned(),
        continuity: None,
    })])?;
    assert!(
        !body.to_string().contains("plain reasoning"),
        "the wire has no field for plain reasoning of an earlier turn: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn redacted_reasoning_survives_the_round_trip() -> Result<()> {
    let (events, error) = decoded(&[
        frames::REDACTED_DELTA,
        frames::REDACTED_STOP,
        frames::STOP_END_TURN,
    ])
    .await?;
    assert!(error.is_none(), "{error:?}");
    let mut token: Option<ContinuityToken> = None;
    for event in events {
        if let StreamEvent::Continuity { fragment, .. } = event {
            token = Some(continuity()?.merge(token, fragment)?);
        }
    }
    let reasoning = ReasoningPart {
        visibility: ReasoningVisibility::Redacted,
        text: String::new(),
        continuity: token,
    };
    let body = request_with(vec![Part::Reasoning(reasoning)])?;
    assert_eq!(
        body["messages"][1]["content"][0]["reasoningContent"]["redactedContent"],
        "QkFTRTY0RU5DUllQVEVEREFUQQ=="
    );
    assert!(
        body["messages"][1]["content"][0]["reasoningContent"]
            .get("reasoningText")
            .is_none(),
        "a redacted block has no visible text"
    );
    Ok(())
}

#[tokio::test]
async fn a_tool_result_names_the_vendor_id_the_call_kept() -> Result<()> {
    let (events, error) = decoded(&[
        frames::TOOL_START,
        frames::TOOL_INPUT_1,
        frames::TOOL_INPUT_2,
        frames::TOOL_STOP,
        frames::STOP_TOOL_USE,
    ])
    .await?;
    assert!(error.is_none(), "{error:?}");
    let mut call: Option<norte_core::ToolCallPart> = None;
    let mut token: Option<ContinuityToken> = None;
    let mut call_id = None;
    for event in events {
        match event {
            StreamEvent::ToolCallStart {
                call_id: id, name, ..
            } => {
                call_id = Some(id);
                call = Some(norte_core::ToolCallPart {
                    call_id: id,
                    name: name.parse()?,
                    arguments: serde_json::json!({ "path": "Cargo.toml" }),
                    continuity: None,
                });
            }
            StreamEvent::Continuity { fragment, .. } => {
                token = Some(continuity()?.merge(token, fragment)?);
            }
            _ => {}
        }
    }
    let mut call = call.ok_or_else(|| Error::Codec("no tool call".to_owned()))?;
    call.continuity = token;
    let id = call_id.ok_or_else(|| Error::Codec("no call id".to_owned()))?;
    let history = vec![
        Message::user("read it"),
        Message::new(Role::Assistant, vec![Part::ToolCall(call)]),
        Message::tool(vec![norte_core::ToolResultPart::text(id, "contents")]),
    ];
    let body = body(&ModelRequest::new(adapter()?.reference().clone(), history))?;
    let call_id = body["messages"][1]["content"][0]["toolUse"]["toolUseId"]
        .as_str()
        .unwrap_or_default();
    assert_eq!(call_id, "tooluse_abc");
    assert_eq!(
        body["messages"][2]["content"][0]["toolResult"]["toolUseId"],
        "tooluse_abc"
    );
    Ok(())
}
