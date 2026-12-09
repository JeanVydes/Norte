//! The decoder's invariants: the lifecycle of a block, the unions of the wire,
//! and the bounds it keeps between frames.
//!
//! The frames are the binary fixtures, so what is checked is the decoder
//! against documents AWS wrote, not against this workspace's own encoder.

use super::shared::*;
use norte_core::StreamLimits;

/// The events of one fixture body, and the error that ended it.
pub(super) async fn run(body: &str) -> Result<(Vec<StreamEvent>, Option<Error>)> {
    decoded_with(body, &StreamLimits::default()).await
}

fn refusal(result: (Vec<StreamEvent>, Option<Error>), needle: &str) -> Result<()> {
    let error = result
        .1
        .ok_or_else(|| Error::Codec(format!("an error was expected, with `{needle}`")))?;
    assert!(
        error.to_string().contains(needle),
        "expected `{needle}` in `{error}`"
    );
    Ok(())
}

#[tokio::test]
async fn a_text_delta_opens_its_block_without_a_start() -> Result<()> {
    let (events, error) = decoded(&[
        frames::TEXT_HELLO,
        frames::TEXT_WORLD,
        frames::TEXT_STOP,
        frames::STOP_END_TURN,
    ])
    .await?;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(text_of(&events), "Hello world");
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, StreamEvent::TextStart { .. }))
            .count(),
        1,
        "the start is reported once, not per delta"
    );
    Ok(())
}

#[tokio::test]
async fn a_reasoning_delta_opens_its_block_without_a_start() -> Result<()> {
    let (events, error) = decoded(&[
        frames::REASONING_TEXT,
        frames::REASONING_STOP,
        frames::STOP_END_TURN,
    ])
    .await?;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, StreamEvent::ReasoningStart { .. }))
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn a_message_start_twice_is_refused() -> Result<()> {
    refusal(
        run(invariants::MESSAGE_START_TWICE).await?,
        "messageStart arrived twice",
    )?;
    Ok(())
}

#[tokio::test]
async fn a_message_stop_twice_is_refused() -> Result<()> {
    refusal(
        run(invariants::STOP_TWICE).await?,
        "messageStop arrived twice",
    )?;
    Ok(())
}

#[tokio::test]
async fn a_delta_after_the_stop_is_refused() -> Result<()> {
    refusal(
        run(invariants::TEXT_AFTER_STOP).await?,
        "content after the stream's messageStop",
    )?;
    Ok(())
}

#[tokio::test]
async fn a_delta_after_a_block_closed_is_refused() -> Result<()> {
    refusal(
        run(invariants::DELTA_AFTER_STOP_BLOCK).await?,
        "already stopped",
    )?;
    Ok(())
}

#[tokio::test]
async fn a_start_twice_for_one_block_is_refused() -> Result<()> {
    refusal(
        run(invariants::START_DUPLICATED).await?,
        "already open or closed",
    )?;
    Ok(())
}

#[tokio::test]
async fn a_block_does_not_change_its_kind() -> Result<()> {
    refusal(run(invariants::TEXT_THEN_REASONING).await?, "which is text")?;
    Ok(())
}

#[tokio::test]
async fn a_stop_of_a_block_that_never_started_is_refused() -> Result<()> {
    refusal(
        run(invariants::STOP_OF_UNKNOWN_BLOCK).await?,
        "which never started",
    )?;
    Ok(())
}

#[tokio::test]
async fn a_tool_block_does_not_survive_the_stop() -> Result<()> {
    let (events, error) = run(invariants::TOOL_AFTER_STOP).await?;
    assert!(error.is_some(), "a block after the stop is a broken stream");
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, StreamEvent::ToolCallDone { .. })),
        "the tool call was never closed as complete"
    );
    Ok(())
}

#[tokio::test]
async fn a_delta_with_two_members_is_refused() -> Result<()> {
    refusal(run(invariants::UNION_TWO_MEMBERS).await?, "several members")?;
    Ok(())
}

#[tokio::test]
async fn a_reasoning_delta_with_two_members_is_refused() -> Result<()> {
    refusal(
        run(invariants::REASONING_UNION_TWO_MEMBERS).await?,
        "several members",
    )?;
    Ok(())
}

#[tokio::test]
async fn a_reasoning_block_does_not_mix_text_and_redacted() -> Result<()> {
    refusal(run(invariants::REASONING_MIXES_REDACTED).await?, "mixes")?;
    Ok(())
}

#[tokio::test]
async fn two_redacted_blobs_are_the_bytes_they_mean() -> Result<()> {
    // `YQ==` is `a` and `Yg==` is `b`: the block holds `ab`, whose encoding is
    // `YWI=`, not the concatenation of the two fragments.
    let (events, error) = run(invariants::REDACTED_TWO_BLOBS).await?;
    assert!(error.is_none(), "{error:?}");
    let fragment = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Continuity { fragment, .. } => Some(fragment.clone()),
            _ => None,
        })
        .ok_or_else(|| Error::Codec("no continuity".to_owned()))?;
    let token = continuity()?.merge(None, fragment)?;
    let norte_bedrock::BedrockContinuityPayload::Reasoning { redacted, .. } =
        norte_bedrock::BedrockContinuityPayload::decode(token.payload())?
    else {
        return Err(Error::Codec("not reasoning".to_owned()));
    };
    assert_eq!(redacted.as_deref(), Some("YWI="));
    Ok(())
}

#[tokio::test]
async fn invalid_base64_is_an_error() -> Result<()> {
    refusal(run(invariants::REDACTED_BAD_BASE64).await?, "base64")?;
    Ok(())
}

#[tokio::test]
async fn an_image_delta_is_preserved_as_the_vendor_sent_it() -> Result<()> {
    let (events, error) = run(invariants::IMAGE_DELTA).await?;
    assert!(error.is_none(), "{error:?}");
    assert!(
        events.iter().any(|event| matches!(
            event,
            StreamEvent::Part { part: Part::Extension(extension), .. }
                if extension.namespace == "bedrock"
        )),
        "the image is kept, not dropped: {events:?}"
    );
    Ok(())
}
