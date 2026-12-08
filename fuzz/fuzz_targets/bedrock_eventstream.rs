#![no_main]

//! Arbitrary bytes into the AWS `EventStream` framing.
//!
//! The framing reads lengths, checksums and offsets that the server controls,
//! so the invariant is that no input reaches a panic, an overflow or unbounded
//! growth: whatever the bytes say, the answer is a frame or a typed error.

use libfuzzer_sys::fuzz_target;
use norte_http::eventstream::{EventStreamDecoder, EventStreamLimits};

fuzz_target!(|data: &[u8]| {
    let limits = EventStreamLimits {
        max_frame_bytes: 64 * 1024,
        max_payload_bytes: 64 * 1024,
        max_headers: 32,
        max_buffered_bytes: 128 * 1024,
    };
    let mut decoder = EventStreamDecoder::new(limits);
    let mut chunk = data;
    while !chunk.is_empty() {
        let take = chunk.len().min(64);
        let (head, tail) = chunk.split_at(take);
        if decoder.push(head).iter().any(Result::is_err) {
            break;
        }
        chunk = tail;
    }
    let _ = decoder.finish();
});
