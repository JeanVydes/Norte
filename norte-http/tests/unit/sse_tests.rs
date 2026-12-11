use super::*;

#[test]
fn decodes_named_events_with_multiline_data() {
    let mut decoder = SseDecoder::new();
    let events = decoder
        .push(b"event: message_start\ndata: {\"a\":\ndata: 1}\n\n")
        .into_iter()
        .collect::<Result<Vec<_>>>()
        .expect("valid frame");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event.as_deref(), Some("message_start"));
    assert_eq!(events[0].data, "{\"a\":\n1}");
}

#[test]
fn survives_arbitrary_chunk_boundaries() {
    let mut decoder = SseDecoder::new();
    assert!(
        decoder.push(b"data: he").is_empty(),
        "a partial chunk completes no event"
    );
    assert!(
        decoder.push(b"llo\n").is_empty(),
        "a partial chunk completes no event"
    );
    let events = decoder
        .push(b"\ndata: world\n\n")
        .into_iter()
        .collect::<Result<Vec<_>>>()
        .expect("valid frames");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].data, "hello");
    assert_eq!(events[1].data, "world");
}

#[test]
fn handles_crlf_and_comments_and_id() {
    let mut decoder = SseDecoder::new();
    let events = decoder
        .push(b": comment\r\nid: 42\r\ndata: done\r\n\r\n")
        .into_iter()
        .collect::<Result<Vec<_>>>()
        .expect("valid frame");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id.as_deref(), Some("42"));
    assert_eq!(events[0].data, "done");
}

#[test]
fn passes_done_sentinel_through_verbatim() {
    let mut decoder = SseDecoder::new();
    let events = decoder
        .push(b"data: [DONE]\n\n")
        .into_iter()
        .collect::<Result<Vec<_>>>()
        .expect("valid frame");
    assert_eq!(events[0].data, "[DONE]");
}

#[test]
fn ignores_blocks_without_a_field() {
    let mut decoder = SseDecoder::new();
    assert!(
        decoder.push(b": just a comment\n\n").is_empty(),
        "a comment block is not an event"
    );
}

#[test]
fn frame_limit_accepts_exact_boundary_with_split_delimiters() {
    for delimiter in [
        b"\n\n".as_slice(),
        b"\r\n\r\n".as_slice(),
        b"\r\r".as_slice(),
    ] {
        let mut decoder = SseDecoder::default();
        let mut frame = b"data: ".to_vec();
        frame.resize(MAX_FRAME_BYTES, b'x');
        assert!(decoder.push(&frame).is_empty(), "no delimiter yet");
        let events = delimiter
            .iter()
            .flat_map(|&byte| decoder.push(&[byte]))
            .collect::<Result<Vec<_>>>()
            .expect("event");
        assert_eq!(events[0].data.len(), MAX_FRAME_BYTES - 6);
        decoder.finish().expect("complete");
    }
}

#[test]
fn oversized_frames_fail_with_or_without_delimiters_and_stay_failed() {
    for suffix in [b"".as_slice(), b"\n\n".as_slice(), b"\r\n\r\n".as_slice()] {
        let mut decoder = SseDecoder::new();
        let mut frame = vec![b'x'; MAX_FRAME_BYTES + 1];
        frame.extend_from_slice(suffix);
        let mut batch = decoder.push(&frame);
        assert_eq!(batch.len(), 1);
        let error = batch.pop().expect("one result").expect_err("oversized");
        assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Decode));
        assert!(decoder.buffer.len() <= MAX_FRAME_BYTES + 3);
        assert!(
            decoder.push(b"data: recovery\n\n").is_empty(),
            "failed decoder is fused"
        );
        assert!(decoder.finish().is_err());
    }
}

#[test]
fn completed_events_before_oversized_frame_are_chunk_invariant() {
    let valid = b"data: preserved\n\n";
    let mut input = valid.to_vec();
    input.resize(input.len() + MAX_FRAME_BYTES + 1, b'x');
    input.extend_from_slice(b"\n\ndata: must not be emitted\n\n");

    let mut outcomes = Vec::new();
    for split in [0, valid.len()] {
        let mut decoder = SseDecoder::new();
        let mut batch = decoder.push(&input[..split]);
        batch.extend(decoder.push(&input[split..]));
        let summary: Vec<_> = batch
            .into_iter()
            .map(|item| {
                item.map(|event| event.data)
                    .map_err(|error| (error.provider_kind(), error.to_string()))
            })
            .collect();
        assert_eq!(summary.len(), 2, "one event, then one terminal error");
        assert_eq!(summary[0].as_deref(), Ok("preserved"));
        let (kind, message) = summary[1].as_ref().expect_err("terminal error");
        assert_eq!(*kind, Some(ProviderErrorKind::Decode));
        assert!(message.contains("8 MiB"));
        assert!(
            decoder.push(b"data: ignored\n\n").is_empty(),
            "fused after error"
        );
        assert!(decoder.finish().is_err());
        outcomes.push(summary);
    }
    assert_eq!(outcomes[0], outcomes[1], "same order, text and error");
}

#[test]
fn finish_discards_incomplete_event_at_the_byte_limit() {
    let mut decoder = SseDecoder::new();
    assert!(decoder.push(&vec![b'x'; MAX_FRAME_BYTES]).is_empty());
    assert!(
        decoder.push(b"\r\n").is_empty(),
        "one line with no blank line"
    );
    decoder.finish().expect("no oversized frame");
}

#[test]
fn mixed_line_endings_bom_and_multibyte_utf8_survive_bytewise_reads() {
    let raw = "\u{feff}data: café\r\nid: 42\rdata: 東京\n\r\n".as_bytes();
    let events = decode_in_chunks(raw, &vec![1; raw.len()]);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].data, "café\n東京");
    assert_eq!(events[0].id.as_deref(), Some("42"));
}

#[test]
fn malformed_utf8_terminates_without_discarding_prior_frames() {
    let mut decoder = SseDecoder::new();
    let events = decoder.push(b"data: ok\n\ndata: \xff\n\ndata: must not be emitted\n\n");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].as_ref().expect("prior frame").data, "ok");
    assert_eq!(
        events[1].as_ref().expect_err("decode").provider_kind(),
        Some(ProviderErrorKind::Decode)
    );
    assert!(decoder.finish().is_err());
}

#[test]
fn aggregate_chunk_size_is_not_a_frame_limit() {
    let frame = format!("data: {}\n\n", "x".repeat(MAX_FRAME_BYTES / 2));
    let input = frame.repeat(3);
    let mut decoder = SseDecoder::new();
    assert_eq!(
        decoder
            .push(input.as_bytes())
            .into_iter()
            .collect::<Result<Vec<_>>>()
            .expect("small frames")
            .len(),
        3
    );
    decoder.finish().expect("complete");
}

/// A tiny deterministic generator so the parser fuzz test reproduces exactly
/// (FR-TEST-3).
struct Fuzz(u64);

impl Fuzz {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 16
    }

    fn byte(&mut self) -> u8 {
        u8::try_from(self.next() % 256).expect("byte")
    }

    fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound.max(1)).unwrap_or(u64::MAX);
        usize::try_from(self.next().checked_rem(bound).unwrap_or(0)).unwrap_or(usize::MAX)
    }
}

fn decode_in_chunks(stream: &[u8], chunks: &[usize]) -> Vec<SseEvent> {
    let mut decoder = SseDecoder::new();
    let mut events = Vec::new();
    let mut offset = 0usize;
    for size in chunks {
        let end = offset.saturating_add(*size).min(stream.len());
        events.extend(decoder.push(&stream[offset..end]));
        offset = end;
        if offset == stream.len() {
            break;
        }
    }
    if offset < stream.len() {
        events.extend(decoder.push(&stream[offset..]));
    }
    events
        .into_iter()
        .collect::<Result<Vec<_>>>()
        .expect("valid frames")
}

#[test]
fn every_chunk_split_decodes_the_same_events() {
    let stream = b"event: a\ndata: one\n\ndata: two\r\n\r\nretry: 100\ndata: three\n\n";
    let whole = decode_in_chunks(stream, &[stream.len()]);
    let byte_by_byte: Vec<usize> = core::iter::repeat_n(1, stream.len()).collect();
    assert_eq!(whole, decode_in_chunks(stream, &byte_by_byte));

    let mut fuzz = Fuzz(99);
    for _ in 0..128 {
        let chunks: Vec<usize> = (0..=fuzz.below(12)).map(|_| 1 + fuzz.below(6)).collect();
        assert_eq!(whole, decode_in_chunks(stream, &chunks));
    }
}

#[test]
fn arbitrary_bytes_never_panic() {
    let mut fuzz = Fuzz(1);
    for _ in 0..512 {
        let len = 1 + fuzz.below(64);
        let bytes: Vec<u8> = (0..len).map(|_| fuzz.byte()).collect();
        let mut decoder = SseDecoder::new();
        let mut events = decoder.push(&bytes);
        events.extend(decoder.push(b"\n\ndata: sentinel\n\n"));
        if let Some(error) = events.iter().find_map(|event| event.as_ref().err()) {
            assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Decode));
            assert!(decoder.push(b"data: ignored\n\n").is_empty());
        } else {
            assert!(
                events
                    .iter()
                    .filter_map(|event| event.as_ref().ok())
                    .any(|event| event.data == "sentinel")
            );
        }
    }
}
