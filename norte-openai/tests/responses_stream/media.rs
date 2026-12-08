use super::shared::*;
use norte_core::{CitationSource, MediaKind, Part, RefusalPart, StreamEvent};

#[tokio::test]
async fn streamed_refusal_becomes_a_refusal_part() {
    let events = drain_partial(&[
        r#"{"type":"response.refusal.delta","output_index":0,"content_index":0,"delta":"I can"}"#,
        r#"{"type":"response.refusal.done","output_index":0,"content_index":0,"refusal":"I cannot help"}"#,
    ])
    .await.expect("events");
    assert_eq!(
        events[0],
        StreamEvent::RefusalDelta {
            index: 0,
            text: "I can".to_owned(),
        }
    );
    assert_eq!(
        events[1],
        StreamEvent::Part {
            index: 0,
            part: Part::Refusal(RefusalPart {
                text: "I cannot help".to_owned(),
            }),
        }
    );
}

#[tokio::test]
async fn streamed_audio_output_is_materialized() {
    let events = drain_partial(&[
        r#"{"type":"response.audio.transcript.delta","response_id":"r","delta":"hello"}"#,
        r#"{"type":"response.audio.delta","response_id":"r","delta":"AQID"}"#,
        r#"{"type":"response.audio.delta","response_id":"r","delta":"BAU="}"#,
        r#"{"type":"response.audio.done","response_id":"r"}"#,
    ])
    .await
    .expect("events");
    let StreamEvent::MediaStart {
        index, kind, mime, ..
    } = &events[0]
    else {
        panic!("expected media start");
    };
    // Every audio event lands on the one index the adapter pinned the stream to.
    let audio_index = *index;
    assert_eq!(*kind, MediaKind::Audio);
    assert_eq!(mime.as_str(), "audio/pcm16");
    assert_eq!(
        events[1],
        StreamEvent::MediaChunk {
            index: audio_index,
            bytes: vec![1, 2, 3],
            last: false,
        }
    );
    assert_eq!(
        events[2],
        StreamEvent::MediaChunk {
            index: audio_index,
            bytes: vec![4, 5],
            last: false,
        }
    );
    let StreamEvent::MediaMetadata { index, metadata } = &events[3] else {
        panic!("expected media metadata");
    };
    assert_eq!(*index, audio_index);
    assert_eq!(metadata.transcript.as_deref(), Some("hello"));
    assert_eq!(
        events[4],
        StreamEvent::MediaChunk {
            index: audio_index,
            bytes: Vec::new(),
            last: true,
        }
    );
}

#[tokio::test]
async fn url_citation_annotations_become_citations() {
    let events = drain_partial(&[
        r#"{"type":"response.output_text.delta","output_index":0,"delta":"see "}"#,
        r#"{"type":"response.output_text.annotation.added","output_index":0,"content_index":0,"annotation_index":0,"annotation":{"type":"url_citation","url":"https://example.test","title":"Example","start_index":0,"end_index":3}}"#,
    ])
    .await.expect("events");
    let StreamEvent::Citation { index, citation } = &events[1] else {
        panic!("expected a citation");
    };
    assert_eq!(*index, 0);
    assert_eq!(
        citation.source,
        CitationSource::Url("https://example.test".to_owned())
    );
    assert_eq!(citation.title.as_deref(), Some("Example"));
}
