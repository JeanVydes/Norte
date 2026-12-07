//! The stream's budgets: one part, the whole answer, and the continuity tokens.
//!
//! Each case is a stream that would be accepted without the budget, so the
//! failure it asserts is the budget's and nothing else.

use norte_core::{Error, Part, StreamAccumulator, StreamEvent, StreamLimits, TextPart};

fn limits(max_total_bytes: usize) -> StreamLimits {
    StreamLimits {
        max_total_bytes,
        ..StreamLimits::default()
    }
}

#[test]
fn many_small_parts_are_bounded_together() {
    // Ten 2-byte deltas on ten indices: each part is far under max_part_bytes,
    // and together they pass a 10-byte total.
    let mut accumulator = StreamAccumulator::new(limits(10));
    let mut failed = None;
    for index in 0..10 {
        let result = accumulator
            .apply(StreamEvent::TextStart { index })
            .and_then(|_| {
                accumulator.apply(StreamEvent::TextDelta {
                    index,
                    text: "ab".to_owned(),
                })
            });
        if let Err(error) = result {
            failed = Some(error);
            break;
        }
    }
    let error = failed.expect("the total budget refuses the seventh part");
    assert!(matches!(error, Error::LimitExceeded { .. }), "{error}");
}

#[test]
fn a_continuity_token_has_its_own_budget() {
    let limits = StreamLimits {
        max_continuity_bytes: 4,
        ..StreamLimits::default()
    };
    let mut accumulator = StreamAccumulator::new(limits);
    let token = norte_core::domain::continuity::ContinuityToken::new(
        norte_core::id::WireFamily::new("acme.wire").expect("family"),
        norte_core::domain::continuity::ContinuityScope::Any,
        1,
        b"0123456789".to_vec(),
    );

    let error = accumulator
        .attach_continuity(0, token)
        .expect_err("ten bytes over a four-byte budget");

    assert!(matches!(error, Error::LimitExceeded { .. }), "{error}");
}

#[test]
fn one_stream_holds_at_most_its_parts() {
    let limits = StreamLimits {
        max_parts: 2,
        ..StreamLimits::default()
    };
    let mut accumulator = StreamAccumulator::new(limits);
    for index in 0..2 {
        accumulator
            .apply(StreamEvent::Part {
                index,
                part: Part::Text(TextPart::new("x")),
            })
            .expect("within the part budget");
    }

    let error = accumulator
        .apply(StreamEvent::Part {
            index: 2,
            part: Part::Text(TextPart::new("x")),
        })
        .expect_err("a third part over a two-part budget");

    assert!(matches!(error, Error::LimitExceeded { .. }), "{error}");
}
