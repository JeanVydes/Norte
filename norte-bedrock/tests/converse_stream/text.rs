//! Text, citations and the transport metadata of a stream.

use super::shared::*;

#[tokio::test]
async fn text_reasoning_and_usage_stream_in_order() -> Result<()> {
    let (events, error) = decoded(&[
        frames::MESSAGE_START,
        frames::TEXT_HELLO,
        frames::TEXT_WORLD,
        frames::TEXT_STOP,
        frames::REASONING_TEXT,
        frames::REASONING_SIGNATURE,
        frames::REASONING_STOP,
        frames::STOP_END_TURN,
        frames::METADATA_USAGE,
    ])
    .await?;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(text_of(&events), "Hello world");
    let reasoning: String = events
        .iter()
        .filter_map(|event| match event {
            StreamEvent::ReasoningDelta { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasoning, "Analyzing the request...");
    assert!(events.iter().any(|event| matches!(
        event,
        StreamEvent::ReasoningStart {
            visibility: ReasoningVisibility::Full,
            ..
        }
    )));
    assert_eq!(finish_of(&events), Some(FinishReason::Stop));
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage.clone()),
            _ => None,
        })
        .ok_or_else(|| Error::Codec("no usage event".to_owned()))?;
    // `norte_core::Usage` counts the cache counters inside the input, and
    // Bedrock reports them outside it: the neutral input is their sum (10 + 8
    // + 1), and each counter keeps its own field.
    assert_eq!(usage.input_tokens, Some(19));
    assert_eq!(usage.output_tokens, Some(2));
    assert_eq!(usage.cache_read_tokens, Some(8));
    assert_eq!(usage.cache_write_tokens, Some(1));
    // The provider's own total is kept, not recomputed.
    assert_eq!(
        usage
            .vendor
            .get("totalTokens")
            .and_then(serde_json::Value::as_u64),
        Some(12)
    );
    Ok(())
}

#[tokio::test]
async fn the_provider_metrics_are_kept_with_the_usage() -> Result<()> {
    let (events, error) = decoded(&[frames::STOP_END_TURN, frames::METADATA_USAGE]).await?;
    assert!(error.is_none(), "{error:?}");
    let usage = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Usage(usage) => Some(usage.clone()),
            _ => None,
        })
        .ok_or_else(|| Error::Codec("no usage event".to_owned()))?;
    assert_eq!(
        usage
            .vendor
            .get("metrics")
            .and_then(|metrics| metrics.get("latencyMs"))
            .and_then(serde_json::Value::as_u64),
        Some(20),
        "the provider's own measurement survives verbatim"
    );
    Ok(())
}

#[tokio::test]
async fn a_citation_is_attached_to_its_block() -> Result<()> {
    let (events, error) =
        decoded(&[frames::TEXT_HELLO, frames::CITATION, frames::STOP_END_TURN]).await?;
    assert!(error.is_none(), "{error:?}");
    let citation = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::Citation { index, citation } => Some((*index, citation.clone())),
            _ => None,
        })
        .ok_or_else(|| Error::Codec("no citation event".to_owned()))?;
    assert_eq!(citation.0, 0, "the block the delta named");
    assert_eq!(
        citation.1.source,
        norte_core::CitationSource::Url("https://example.test/doc".to_owned())
    );
    assert_eq!(citation.1.title.as_deref(), Some("Doc"));
    Ok(())
}

#[tokio::test]
async fn the_response_head_metadata_reaches_the_stream() -> Result<()> {
    use futures_util::StreamExt as _;

    let response = HttpResponse {
        head: HttpHead {
            status: 200,
            request_id: Some("req-42".to_owned()),
            retry_count: 2,
            headers: norte_http::Headers::new(),
        },
        body: norte_http::ported::body_of(bytes(frames::STOP_END_TURN)?),
    };
    let stream = norte_bedrock::converse::EventStreamEvent::stream_of(response);
    let model = GenerationWire::decode_stream(&adapter()?, stream);
    let events: Vec<_> = model.collect::<Vec<_>>().await;
    let metadata = events
        .iter()
        .find_map(|event| match event {
            Ok(StreamEvent::ResponseMetadata {
                http_status,
                retry_count,
                provider_request_id,
                ..
            }) => Some((*http_status, *retry_count, provider_request_id.clone())),
            _ => None,
        })
        .ok_or_else(|| Error::Codec("no metadata event".to_owned()))?;
    assert_eq!(metadata, (Some(200), Some(2), Some("req-42".to_owned())));
    Ok(())
}
