use super::shared::*;

#[test]
fn media_deltas_assemble_into_one_typed_part() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::MediaStart {
            index: 0,
            kind: MediaKind::Image,
            mime: MimeType::new("image/png").expect("mime"),
            metadata: MediaMetadata {
                width: Some(1024),
                height: Some(768),
                ..MediaMetadata::default()
            },
        })
        .expect("start");
    accumulator
        .apply(StreamEvent::MediaChunk {
            index: 0,
            bytes: vec![1, 2],
            last: false,
        })
        .expect("chunk");
    let completed = accumulator
        .apply(StreamEvent::MediaChunk {
            index: 0,
            bytes: vec![3, 4],
            last: true,
        })
        .expect("chunk")
        .expect("completed part");
    let Part::Media(media) = completed else {
        panic!("expected a media part");
    };
    assert_eq!(media.kind, MediaKind::Image);
    assert_eq!(media.mime.as_str(), "image/png");
    assert_eq!(media.metadata.width, Some(1024));
    assert_eq!(media.metadata.height, Some(768));
    assert_eq!(media.source, MediaSource::Inline(vec![1, 2, 3, 4]));
    let result = accumulator.finish().expect("finish");
    assert_eq!(result.parts, vec![Part::Media(media)]);
    assert_eq!(result.finish_reason, None);
}

#[test]
fn media_metadata_settles_after_the_bytes_start() {
    let mut accumulator = accumulator();
    accumulator
        .apply(StreamEvent::MediaStart {
            index: 0,
            kind: MediaKind::Audio,
            mime: MimeType::new("audio/pcm16").expect("mime"),
            metadata: MediaMetadata::default(),
        })
        .expect("start");
    accumulator
        .apply(StreamEvent::MediaChunk {
            index: 0,
            bytes: vec![1, 2],
            last: false,
        })
        .expect("chunk");
    accumulator
        .apply(StreamEvent::MediaMetadata {
            index: 0,
            metadata: MediaMetadata {
                transcript: Some("hi".to_owned()),
                ..MediaMetadata::default()
            },
        })
        .expect("metadata");
    let completed = accumulator
        .apply(StreamEvent::MediaChunk {
            index: 0,
            bytes: Vec::new(),
            last: true,
        })
        .expect("chunk")
        .expect("completed part");
    let Part::Media(media) = completed else {
        panic!("expected a media part");
    };
    assert_eq!(media.metadata.transcript.as_deref(), Some("hi"));
    assert_eq!(media.source, MediaSource::Inline(vec![1, 2]));
}
