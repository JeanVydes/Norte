//! The same native `GenerateContent` payload is carried by batch records and SSE.
use futures_util::StreamExt;
use norte_core::{GenerationCapabilities, Result, StreamEvent, batch::ItemOutcome};
use norte_gemini::{GeminiGenerate, batch::decode_record, generate::output::Generated, presets};
use norte_http::{AuthScheme, VendorProfile};
use norte_http::{GenerationWire, ServiceBinding, SseEvent};

fn adapter() -> Result<GeminiGenerate> {
    let profile = VendorProfile::builder()
        .preset(presets::generate_content()?)
        .auth(AuthScheme::header("x-goog-api-key", "fixture"))
        .build()?;
    let service = ServiceBinding::builder(profile).build()?;
    GeminiGenerate::new(
        service.bind_model("fixture")?,
        GenerationCapabilities::default(),
    )
}

const RESPONSE: &str = r#"{
  "responseId":"r","candidates":[{"index":0,"content":{"role":"model","parts":[
    {"text":"answer"},{"functionCall":{"id":"c","name":"lookup","args":{"query":"x"},"futureField":true},"thoughtSignature":"opaque"},
    {"inlineData":{"mimeType":"image/png","data":"AQID"}},{"futureModality":{"id":42}}
  ]},"finishReason":"STOP","citationMetadata":{"citationSources":[{"uri":"https://example.test/source"}]},
  "safetyRatings":[{"category":"X","severity":"LOW"}]}],
  "usageMetadata":{"promptTokenCount":2,"totalTokenCount":7,"futureBillableUnits":5}
}"#;

fn record(response: &str) -> String {
    format!(r#"{{"key":"k","response":{response}}}"#)
}
fn stream(response: &str) -> norte_http::SseStream {
    Box::pin(futures_util::stream::iter([Ok(SseEvent {
        data: response.into(),
        ..SseEvent::default()
    })]))
}

#[tokio::test]
async fn file_and_stream_share_native_content_usage_and_source_contracts() -> Result<()> {
    let ItemOutcome::Succeeded(generated) = decode_record(record(RESPONSE).as_bytes())?.outcome
    else {
        panic!("expected generated result");
    };
    let generated: Generated = generated;
    let usage = generated.usage_metadata.expect("usage").into_usage(None)?;
    let candidate = generated.candidates.first().expect("candidate");
    let content = candidate.content.as_ref().expect("content");
    assert_eq!(
        content.parts[1]
            .function_call
            .as_ref()
            .expect("call")
            .id
            .as_deref(),
        Some("c")
    );
    assert_eq!(content.parts[3].extra["futureModality"]["id"], 42);
    assert_eq!(
        candidate
            .citation_metadata
            .as_ref()
            .expect("citations")
            .citation_sources[0]
            .uri
            .as_deref(),
        Some("https://example.test/source")
    );
    assert_eq!(candidate.safety_ratings[0].severity.as_deref(), Some("LOW"));
    let events = adapter()?
        .decode_stream(stream(RESPONSE))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    assert!(
        events
            .iter()
            .any(|e| matches!(e,StreamEvent::Usage(actual) if actual == &usage))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e,StreamEvent::MediaChunk{bytes,..} if bytes.as_slice()==[1,2,3]))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e,StreamEvent::ToolCallStart{name,..} if name=="lookup"))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::Citation { index: 0, .. }))
    );
    Ok(())
}

#[tokio::test]
async fn malformed_known_fields_cannot_escape_as_extensions() -> Result<()> {
    for response in [
        r#"{"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"image/png"}}]}}]}"#,
        r#"{"candidates":[{"content":{"parts":[{"functionCall":{"name":"x","args":[]}}]}}]}"#,
        r#"{"usageMetadata":{"promptTokenCount":"3"}}"#,
        r#"{"candidates":[{"logprobsResult":{"chosenCandidates":[{"logProbability":"bad"}]}}]}"#,
    ] {
        assert!(decode_record(record(response).as_bytes()).is_err());
        assert!(
            adapter()?
                .decode_stream(stream(response))
                .next()
                .await
                .expect("error event")
                .is_err()
        );
    }
    Ok(())
}

#[test]
fn batch_does_not_merge_candidates_or_invent_content_for_a_block() -> Result<()> {
    let output=decode_record(record(r#"{"candidates":[{"index":1,"content":{"parts":[{"text":"one"}]}},{"index":2,"finishReason":"SAFETY"}]}"#).as_bytes())?;
    let ItemOutcome::Succeeded(output) = output.outcome else {
        panic!("expected native candidates");
    };
    assert_eq!(output.candidates.len(), 2);
    assert_eq!(output.candidates[0].index, Some(1));
    assert!(output.candidates[1].content.is_none());
    Ok(())
}
