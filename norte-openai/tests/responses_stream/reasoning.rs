use super::shared::*;
use norte_core::ContinuityAdapter;
use norte_core::{FinishReason, MediaKind, ReasoningVisibility, StreamEvent};

#[tokio::test]
async fn function_calls_carry_their_vendor_identity() {
    let events = drain(&[
        r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","name":"lookup"}}"#,
        r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":"{\"q\":"}"#,
        r#"{"type":"response.function_call_arguments.delta","output_index":0,"delta":"1}"}"#,
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"lookup","arguments":"{\"q\":1}"}}"#,
        r#"{"type":"response.completed","response":{"status":"completed","usage":{}}}"#,
    ])
    .await.expect("events");
    let StreamEvent::ToolCallStart { index, name, .. } = &events[0] else {
        panic!("expected tool call start");
    };
    assert_eq!(*index, 0);
    assert_eq!(name, "lookup");
    let mut arguments = String::new();
    let mut fragment = None;
    for event in &events[1..] {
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
        .expect("continuity")
        .decode(
            &continuity()
                .expect("continuity")
                .merge(None, fragment.expect("fragment"))
                .expect("merge"),
        )
        .expect("decode");
    assert_eq!(decoded["call_id"], "call_1");
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::ToolCalls))
    );
}

#[tokio::test]
async fn reasoning_summary_streams_then_settles_with_continuity() {
    let events = drain(&[
        r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning","id":"rs_1","summary":[]}}"#,
        r#"{"type":"response.reasoning_summary_text.delta","output_index":0,"delta":"think"}"#,
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"think"}],"encrypted_content":"enc"}}"#,
        r#"{"type":"response.completed","response":{"status":"completed","usage":{}}}"#,
    ])
    .await.expect("events");
    assert_eq!(
        events[0],
        StreamEvent::ReasoningStart {
            index: 0,
            visibility: ReasoningVisibility::Summary,
        }
    );
    assert_eq!(
        events[1],
        StreamEvent::ReasoningDelta {
            index: 0,
            text: "think".to_owned()
        }
    );
    let StreamEvent::Continuity { fragment, .. } = &events[2] else {
        panic!("expected continuity");
    };
    let decoded = continuity()
        .expect("continuity")
        .decode(
            &continuity()
                .expect("continuity")
                .merge(None, fragment.clone())
                .expect("merge"),
        )
        .expect("decode");
    assert_eq!(decoded["encrypted_content"], "enc");
}

#[tokio::test]
async fn incomplete_responses_finish_as_length() {
    let events = drain(&[
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"partial"}"#,
        r#"{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"},"usage":{}}}"#,
    ])
    .await.expect("events");
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Length))
    );
}

#[tokio::test]
async fn image_generation_output_is_materialized() {
    let events = drain_partial(&[
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"image_generation_call","result":"AQID","status":"completed","size":"16x16"}}"#,
    ])
    .await.expect("events");
    let StreamEvent::MediaStart {
        kind,
        mime,
        metadata,
        ..
    } = &events[0]
    else {
        panic!("expected media start");
    };
    assert_eq!(*kind, MediaKind::Image);
    assert_eq!(mime.as_str(), "image/png");
    assert_eq!(metadata.width, Some(16));
    assert_eq!(metadata.height, Some(16));
    assert_eq!(
        events[1],
        StreamEvent::MediaChunk {
            index: 0,
            bytes: vec![1, 2, 3],
            last: true,
        }
    );
}

#[tokio::test]
async fn incomplete_tool_call_reports_the_provider_finish_reason() {
    let events = drain(&[
        r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","name":"lookup"}}"#,
        r#"{"type":"response.incomplete","response":{"status":"incomplete","incomplete_details":{"reason":"max_output_tokens"}}}"#,
    ])
    .await.expect("events");
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Finish(FinishReason::Length))
    );
}
