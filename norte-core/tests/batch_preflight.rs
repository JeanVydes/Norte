//! Opt-in reproducible local serialization probe. No provider or transport is involved.
//! Run: `cargo test --locked -p norte-core --test batch_preflight -- --ignored --nocapture`.
//! Capacity is the largest single preflight output buffer, not RSS or total allocator traffic.
use norte_core::{
    Message, ModelRef, ModelRequest, Result, batch::BatchBody, wire::encode_json_bounded,
};
use std::{hint::black_box, time::Instant};

#[test]
#[ignore = "local timing comparison; not a latency gate"]
fn compare_batch_host_preflight() -> Result<()> {
    let model = ModelRef::new("fixture".parse()?, "fixture".parse()?);
    let rows: Vec<_> = (0..1000)
        .map(|i| {
            let text = format!("{i}: café\t🪶\n\"quoted\"\\").repeat(64);
            ModelRequest::new(model.clone(), vec![Message::user(text)])
        })
        .collect();
    let limit = 64 * 1024;
    let preflight = BatchBody::new(limit);
    println!(
        "rows,round,old_first,buffered_ns,counted_ns,buffered_bytes_total,buffered_peak_vec_capacity,counted_vec_capacity"
    );
    for size in [1, 100, 1000] {
        let mut total = 0usize;
        let mut peak = 0;
        for row in rows.iter().take(size) {
            let stored = encode_json_bounded(row, limit, "batch host item bytes")?;
            preflight.check_item(row)?; // Warm both measured paths outside the timer.
            total = total.saturating_add(stored.len());
            peak = peak.max(stored.capacity());
        }
        for round in 0..7 {
            let buffered = || -> Result<_> {
                let start = Instant::now();
                for row in rows.iter().take(size) {
                    let encoded =
                        encode_json_bounded(black_box(row), limit, "batch host item bytes")?;
                    drop(black_box(encoded));
                }
                Ok(start.elapsed().as_nanos())
            };
            let counted = || -> Result<_> {
                let start = Instant::now();
                for row in rows.iter().take(size) {
                    preflight.check_item(black_box(row))?;
                }
                Ok(start.elapsed().as_nanos())
            };
            let old_first = round % 2 == 0;
            let (old, new) = if old_first {
                (buffered()?, counted()?)
            } else {
                let new = counted()?;
                (buffered()?, new)
            };
            println!("{size},{round},{old_first},{old},{new},{total},{peak},0");
        }
    }
    Ok(())
}
