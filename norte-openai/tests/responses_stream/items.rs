use super::shared::*;
use futures_util::StreamExt;
use norte_core::{CitationSource, Part, ProviderErrorKind, StreamEvent};

#[tokio::test]
async fn file_citations_name_the_provider_file() {
    let events = drain_partial(&[
        r#"{"type":"response.output_text.annotation.added","output_index":0,"annotation":{"type":"file_citation","file_id":"file_1","filename":"notes.txt","index":0}}"#,
    ])
    .await.expect("events");
    let StreamEvent::Citation { citation, .. } = &events[0] else {
        panic!("expected a citation");
    };
    let CitationSource::ProviderFile { provider, file_id } = &citation.source else {
        panic!("expected a provider file source");
    };
    assert_eq!(provider.as_str(), "openai");
    assert_eq!(file_id, "file_1");
    assert_eq!(citation.title.as_deref(), Some("notes.txt"));
}

#[tokio::test]
async fn provider_tool_items_are_typed() {
    let events = drain_partial(&[
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"web_search_call","id":"ws_1","status":"completed","action":{"type":"search","query":"rust"}}}"#,
        r#"{"type":"response.output_item.done","output_index":1,"item":{"type":"file_search_call","id":"fs_1","status":"completed","queries":["rust"],"results":[{"file_id":"f_1","text":"fast"}]}}"#,
    ])
    .await.expect("events");
    let StreamEvent::ProviderToolCall { tool, input, .. } = &events[1] else {
        panic!("expected a provider tool call, got {events:?}");
    };
    assert_eq!(tool.namespace, "openai");
    assert_eq!(tool.name, "web_search");
    assert_eq!(input["action"]["query"], "rust");
    let StreamEvent::ProviderToolResult { tool, output, .. } = &events[3] else {
        panic!("expected a provider tool result, got {events:?}");
    };
    assert_eq!(tool.name, "file_search");
    assert_eq!(output["results"][0]["text"], "fast");
}

#[tokio::test]
async fn host_executed_items_round_trip_as_extensions() {
    let events = drain_partial(&[
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"custom_tool_call","call_id":"c_1","name":"run","input":"x"}}"#,
    ])
    .await.expect("events");
    let StreamEvent::Part {
        part: Part::Extension(extension),
        ..
    } = &events[0]
    else {
        panic!("expected an extension part");
    };
    assert_eq!(extension.namespace, "openai");
    assert_eq!(extension.data["type"], "custom_tool_call");
    assert_eq!(extension.data["input"], "x");
}

#[tokio::test]
async fn failures_and_unknown_events_are_handled() {
    let mut stream = decode(stream_of(&[
        r#"{"type":"keepalive"}"#,
        r#"{"type":"response.failed","response":{"error":{"code":"server_error","message":"boom"}}}"#,
    ]))
    .expect("decoder");
    let error = stream.next().await.expect("some").expect_err("error");
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Other));

    let done = drain_partial(&["[DONE]", r#"{"type":"response.created"}"#])
        .await
        .expect("events");
    assert!(
        done.is_empty(),
        "the sentinel and the creation marker are dropped"
    );
}
