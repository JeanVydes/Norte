use super::shared::*;

#[tokio::test]
async fn thinking_settles_into_a_replayable_block() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"why"}}"#,
        r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
    ])
    .await;
    assert_eq!(
        events[0],
        StreamEvent::ReasoningStart {
            index: 0,
            visibility: ReasoningVisibility::Full,
        }
    );
    assert_eq!(
        events[1],
        StreamEvent::ReasoningDelta {
            index: 0,
            text: "why".to_owned()
        }
    );
    let StreamEvent::Continuity { fragment, .. } = &events[2] else {
        panic!("expected continuity");
    };
    let decoded = continuity()
        .decode(&continuity().merge(None, fragment.clone()).expect("merge"))
        .expect("decode");
    assert_eq!(decoded["thinking"], "why");
    assert_eq!(decoded["signature"], "sig");
}

#[tokio::test]
async fn unknown_blocks_round_trip_as_extensions() {
    let events = drain_partial(&[
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"container_upload","file_id":"file_1"}}"#,
        r#"{"type":"content_block_stop","index":0}"#,
    ])
    .await;
    let StreamEvent::Part { part, .. } = &events[0] else {
        panic!("expected an extension part");
    };
    let Part::Extension(extension) = part else {
        panic!("expected an extension");
    };
    assert_eq!(extension.namespace, "anthropic");
    assert_eq!(extension.data["type"], "container_upload");
    assert_eq!(extension.data["file_id"], "file_1");
}
