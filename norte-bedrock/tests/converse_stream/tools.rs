//! Tool calls: their ids, their arguments and how they close.

use super::shared::*;

#[tokio::test]
async fn a_tool_call_keeps_its_vendor_id_and_streams_its_arguments() -> Result<()> {
    let (events, error) = decoded(&[
        frames::TOOL_START,
        frames::TOOL_INPUT_1,
        frames::TOOL_INPUT_2,
        frames::TOOL_STOP,
        frames::STOP_TOOL_USE,
    ])
    .await?;
    assert!(error.is_none(), "{error:?}");
    let arguments: String = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ToolCallDelta { arguments, .. } => Some(arguments.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(arguments, r#"{"path":"Cargo.toml"}"#);
    assert_eq!(finish_of(&events), Some(FinishReason::ToolCalls));
    let fragment = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Continuity { fragment, .. } => Some(fragment.clone()),
            _ => None,
        })
        .ok_or_else(|| Error::Codec("no continuity fragment".to_owned()))?;
    let token = continuity()?.merge(None, fragment)?;
    assert_eq!(
        norte_bedrock::BedrockContinuityPayload::decode(token.payload())?,
        norte_bedrock::BedrockContinuityPayload::ToolUse {
            vendor_id: "tooluse_abc".to_owned()
        }
    );
    Ok(())
}

#[tokio::test]
async fn parallel_tool_calls_keep_separate_ids() -> Result<()> {
    let (events, error) = decoded(&[
        frames::TOOL_START,
        frames::TOOL_INPUT_1,
        frames::TOOL_INPUT_2,
        frames::TOOL_STOP,
        frames::TOOL2_START,
        frames::TOOL2_INPUT,
        frames::TOOL2_STOP,
        frames::STOP_TOOL_USE,
    ])
    .await?;
    assert!(error.is_none(), "{error:?}");
    let ids: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ToolCallStart { call_id, .. } => Some(*call_id),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1], "each call has its own id");
    let mut vendor = Vec::new();
    for event in &events {
        let StreamEvent::Continuity { fragment, .. } = event else {
            continue;
        };
        let token = continuity()?.merge(None, fragment.clone())?;
        if let norte_bedrock::BedrockContinuityPayload::ToolUse { vendor_id } =
            norte_bedrock::BedrockContinuityPayload::decode(token.payload())?
        {
            vendor.push(vendor_id);
        }
    }
    assert_eq!(vendor, vec!["tooluse_abc", "tooluse_def"]);
    Ok(())
}

#[tokio::test]
async fn a_max_tokens_stop_with_a_partial_call_is_not_a_valid_call() -> Result<()> {
    let (events, error) = decoded(&[
        frames::TOOL_START,
        frames::TOOL_INPUT_1,
        frames::STOP_MAX_TOKENS,
    ])
    .await?;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(finish_of(&events), Some(FinishReason::Length));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, StreamEvent::ToolCallDone { .. })),
        "an unfinished call is never closed as if it were complete"
    );
    Ok(())
}
