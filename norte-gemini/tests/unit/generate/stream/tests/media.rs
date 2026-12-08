//! Tests for the media parts a stream materializes.

use super::super::*;
use super::fixtures::*;
use norte_core::{MediaKind, MediaSource, Part};
use serde_json::json;

#[tokio::test]
async fn inline_media_is_materialized() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"image/png","data":"AQID"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::MediaStart {
        index, kind, mime, ..
    } = &events[0]
    else {
        panic!("expected media start");
    };
    assert_eq!(*index, 0);
    assert_eq!(*kind, MediaKind::Image);
    assert_eq!(mime.as_str(), "image/png");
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
async fn audio_output_is_materialized_as_audio() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"inlineData":{"mimeType":"audio/wav","data":"AQID"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::MediaStart { kind, mime, .. } = &events[0] else {
        panic!("expected media start");
    };
    assert_eq!(*kind, MediaKind::Audio);
    assert_eq!(mime.as_str(), "audio/wav");
}
#[tokio::test]
async fn video_output_is_materialized_as_video() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"fileData":{"mimeType":"video/mp4","fileUri":"https://example.test/a.mp4"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::Part {
        part: Part::Media(media),
        ..
    } = &events[0]
    else {
        panic!("expected media part");
    };
    assert_eq!(media.kind, MediaKind::Video);
}
#[tokio::test]
async fn vendor_file_output_is_a_url_for_the_engine_to_ingest() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"fileData":{"mimeType":"image/jpeg","fileUri":"https://example.test/a.jpg"}}]}}]}"#,
    ])
    .await;
    let StreamEvent::Part {
        index,
        part: Part::Media(media),
    } = &events[0]
    else {
        panic!("expected media part");
    };
    assert_eq!(*index, 0);
    assert_eq!(media.kind, MediaKind::Image);
    assert_eq!(
        media.source,
        MediaSource::Url("https://example.test/a.jpg".to_owned())
    );
}
#[tokio::test]
async fn video_metadata_is_carried_on_the_media_part() {
    let events = drain_partial(&[
        r#"{"candidates":[{"content":{"parts":[{"fileData":{"mimeType":"video/mp4","fileUri":"https://example.test/a.mp4"},"videoMetadata":{"startOffset":"1s","endOffset":"10s","fps":5}}]}}]}"#,
    ])
    .await;
    let StreamEvent::Part {
        part: Part::Media(media),
        ..
    } = &events[0]
    else {
        panic!("expected media part");
    };
    assert_eq!(media.kind, MediaKind::Video);
    assert_eq!(
        media.metadata.extension["google.video_metadata"],
        json!({"startOffset": "1s", "endOffset": "10s", "fps": 5})
    );
}
