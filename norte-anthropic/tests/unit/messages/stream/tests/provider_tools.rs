use super::shared::*;

#[tokio::test]
async fn tool_use_streams_arguments_and_keeps_the_vendor_id() {
    let events = drain(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"lookup"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"q\":"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"1}"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}"#,
    ])
    .await;
    let StreamEvent::ToolCallStart { name, .. } = &events[0] else {
        panic!("expected tool call start");
    };
    assert_eq!(name, "lookup");
    let mut arguments = String::new();
    let mut fragment = None;
    for event in &events {
        match event {
            StreamEvent::ToolCallDelta {
                arguments: delta, ..
            } => arguments.push_str(delta),
            StreamEvent::Continuity {
                fragment: value, ..
            } => fragment = Some(value.clone()),
            _ => {}
        }
    }
    assert_eq!(arguments, r#"{"q":1}"#);
    let decoded = continuity()
        .decode(
            &continuity()
                .merge(None, fragment.expect("fragment"))
                .expect("merge"),
        )
        .expect("decode");
    assert_eq!(decoded["tool_use_id"], "toolu_1");
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::ToolCalls))
    );
}

#[tokio::test]
async fn provider_server_tool_use_becomes_a_typed_call() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","id":"srvtoolu_1","name":"web_search","input":{}}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"query\":\"rust\"}"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
    ])
    .await;
    let StreamEvent::ProviderToolCall { tool, input, .. } = &events[1] else {
        panic!("expected a provider tool call, got {events:?}");
    };
    assert_eq!(tool.namespace, "anthropic");
    assert_eq!(tool.name, "web_search");
    assert_eq!(input["query"], "rust");
    assert!(matches!(
        events[0],
        StreamEvent::Continuity { index: 0, .. }
    ));
}

#[tokio::test]
async fn a_provider_result_correlates_with_its_call() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","id":"srvtoolu_1","name":"web_search","input":{"query":"rust"}}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
        r#"{"type":"content_block_start","index":1,"content_block":{"type":"web_search_tool_result","tool_use_id":"srvtoolu_1","content":[{"type":"web_search_result","title":"Rust","url":"https://rust-lang.org"}]}}"#,
        r#"{"type":"content_block_stop","index":1}"#,
    ])
    .await;
    let StreamEvent::ProviderToolCall { call_id, .. } = &events[1] else {
        panic!("expected a call, got {events:?}");
    };
    let StreamEvent::ProviderToolResult {
        call_id: result_id,
        tool,
        output,
        ..
    } = &events[3]
    else {
        panic!("expected a result, got {events:?}");
    };
    assert_eq!(result_id, call_id);
    assert_eq!(tool.name, "web_search");
    assert_eq!(output[0]["url"], "https://rust-lang.org");
}
