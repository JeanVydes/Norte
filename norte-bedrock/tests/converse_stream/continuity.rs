//! What a block leaves behind for the next request: the whole signed block, and
//! the redacted bytes unmodified.

use super::shared::*;

#[tokio::test]
async fn signed_reasoning_survives_the_round_trip() -> Result<()> {
    let reasoning = reasoning_block(&[
        frames::REASONING_TEXT,
        frames::REASONING_SIGNATURE,
        frames::REASONING_STOP,
        frames::STOP_END_TURN,
    ])
    .await?;
    // The late signature belongs to the same block: one part, not two.
    let history = vec![
        Message::user("what is in Cargo.toml?"),
        Message::new(Role::Assistant, vec![Part::Reasoning(reasoning)]),
    ];
    let body = body(&ModelRequest::new(adapter()?.reference().clone(), history))?;
    let block = &body["messages"][1]["content"][0]["reasoningContent"];
    assert_eq!(block["reasoningText"]["text"], "Analyzing the request...");
    assert_eq!(block["reasoningText"]["signature"], "opaque_signature");
    // The text is not duplicated: one block, one text.
    assert_eq!(
        body["messages"][1]["content"].as_array().map(Vec::len),
        Some(1)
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
    let history = vec![Message::new(
        Role::Assistant,
        vec![Part::Reasoning(reasoning)],
    )];
    let body = body(&ModelRequest::new(adapter()?.reference().clone(), history))?;
    assert_eq!(
        body["messages"][0]["content"][0]["reasoningContent"]["redactedContent"],
        "QkFTRTY0RU5DUllQVEVEREFUQQ=="
    );
    Ok(())
}

#[tokio::test]
async fn a_foreign_model_continuity_is_not_replayed() -> Result<()> {
    let reasoning = reasoning_block(&[
        frames::REASONING_TEXT,
        frames::REASONING_SIGNATURE,
        frames::REASONING_STOP,
        frames::STOP_END_TURN,
    ])
    .await?;
    let token = reasoning
        .continuity
        .clone()
        .ok_or_else(|| Error::Codec("no token".to_owned()))?;
    let other: norte_core::ModelRef = "bedrock/another.model-v1:0".parse()?;
    assert_eq!(
        continuity()?.replay(&other, &[], &token),
        norte_core::ReplayDecision::Drop
    );
    let own = adapter()?.reference().clone();
    assert_eq!(
        continuity()?.replay(&own, &[], &token),
        norte_core::ReplayDecision::Replay
    );
    Ok(())
}
