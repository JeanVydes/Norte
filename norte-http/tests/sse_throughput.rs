//! Opt-in, transport-free timing probe of the public SSE decoder. No JSON wire mapping.
use norte_http::sse::{SseDecoder, SseEvent};
use std::{fmt::Write as _, hint::black_box, time::Instant};

const EVENTS: usize = 2048;
const DATA: &str = "café 🪶\nsecond line";

fn fixture() -> Result<String, std::fmt::Error> {
    let mut stream = String::new();
    for id in 0..EVENTS {
        writeln!(
            stream,
            "id: {id}\nevent: delta\ndata: café 🪶\ndata: second line\n"
        )?;
    }
    Ok(stream)
}

fn decode(bytes: &[u8], chunk: usize, mut consume: impl FnMut(SseEvent)) -> norte_core::Result<()> {
    let mut decoder = SseDecoder::new();
    for part in bytes.chunks(chunk) {
        for event in decoder.push(part) {
            consume(event?);
        }
    }
    decoder.finish()
}

#[test]
#[ignore = "opt-in local microbenchmark; timings are not a CI gate"]
fn parse_valid_sse_in_chunks() -> Result<(), Box<dyn std::error::Error>> {
    let stream = fixture()?;
    let bytes = stream.as_bytes();
    for chunk in [64, 4096] {
        let mut count = 0;
        decode(bytes, chunk, |event| {
            assert_eq!(event.id.as_deref(), Some(count.to_string().as_str()));
            assert_eq!(event.event.as_deref(), Some("delta"));
            assert_eq!(event.data, DATA);
            count += 1;
        })?;
        assert_eq!(count, EVENTS);
    }
    println!("chunk_bytes,round,position,events,chunks,input_bytes,elapsed_ns");
    for round in 0..7 {
        let order = if round % 2 == 0 {
            [64, 4096]
        } else {
            [4096, 64]
        };
        for (position, chunk) in order.into_iter().enumerate() {
            let mut count = 0;
            let start = Instant::now();
            decode(black_box(bytes), chunk, |event| {
                drop(black_box(event));
                count += 1;
            })?;
            let elapsed = start.elapsed().as_nanos();
            assert_eq!(count, EVENTS);
            println!(
                "{chunk},{round},{position},{EVENTS},{},{},{elapsed}",
                bytes.len().div_ceil(chunk),
                bytes.len()
            );
        }
    }
    Ok(())
}
