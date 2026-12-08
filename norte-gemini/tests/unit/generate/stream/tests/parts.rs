//! Tests for tool calls, provider-executed code and unknown parts.

use super::super::*;
use super::fixtures::*;
use norte_core::Part;
use serde_json::json;

#[tokio::test]
async fn function_calls_keep_their_signature() {
    let events = drain(&[
        r#"{"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"lookup","args":{"q":1}},"thoughtSignature":"sig"}]},"finishReason":"STOP"}]}"#,
    ])
    .await;
    let StreamEvent::ToolCallStart { index, name, .. } = &events[0] else {
        panic!("expected tool call start");
    };
    assert_eq!(*index, 0);
    assert_eq!(name, "lookup");
    let args = events
        .iter()
        .find_map(|event| match event {
            StreamEvent::ToolCallDelta { arguments, .. } => Some(arguments.clone()),
            _ => None,
        })
        .expect("arguments");
    assert_eq!(args, r#"{"q":1}"#);
    let decoded = decode_continuity(&events);
    assert_eq!(decoded["functionCall"]["name"], "lookup");
    assert_eq!(decoded["thoughtSignature"], "sig");
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::ToolCalls))
    );
}
#[tokio::test]
async fn code_execution_parts_become_typed_provider_parts() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"executableCode":{"language":"PYTHON","code":"1+1"}}]}}]}"#,
        r#"{"candidates":[{"content":{"parts":[{"codeExecutionResult":{"outcome":"OUTCOME_OK","output":"2"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::ProviderToolCall {
        call_id,
        tool,
        input,
        ..
    } = &events[1]
    else {
        panic!("expected a provider tool call, got {events:?}");
    };
    assert_eq!(tool.namespace, "google");
    assert_eq!(tool.name, "code_execution");
    assert_eq!(input["code"], "1+1");
    let StreamEvent::ProviderToolResult {
        call_id: result_id,
        output,
        ..
    } = &events[3]
    else {
        panic!("expected a provider tool result, got {events:?}");
    };
    assert_eq!(result_id, call_id);
    assert_eq!(output["outcome"], "OUTCOME_OK");
    assert_eq!(output["output"], "2");
}
#[tokio::test]
async fn unknown_parts_round_trip_as_extensions() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"vendorExtension":{"payload":[1,2,3]}}]}}]}"#,
    ])
    .await;
    let StreamEvent::Part {
        part: Part::Extension(extension),
        ..
    } = &events[0]
    else {
        panic!("expected extension part");
    };
    assert_eq!(extension.namespace, "google");
    assert_eq!(
        extension.data["vendorExtension"]["payload"],
        json!([1, 2, 3])
    );
}
#[tokio::test]
async fn empty_parts_are_ignored() {
    let events = drain_partial(&[r#"{"candidates":[{"content":{"parts":[{}]}}]}"#]).await;
    assert!(events.is_empty(), "an empty part yields no event");
}
