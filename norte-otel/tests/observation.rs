//! The observation itself: what it keeps, what it refuses to keep, and what
//! its `Debug` may print.

use std::time::Duration;

use norte_core::{FinishReason, StreamEvent, Usage};
use norte_otel::{Observation, Outcome};

/// One usage snapshot; `Usage` is non-exhaustive outside its crate, so it is
/// built field by field.
fn usage() -> Usage {
    let mut usage = Usage::default();
    usage.input_tokens = Some(10);
    usage.output_tokens = Some(20);
    usage
        .vendor
        .insert("MARKER-VENDOR-1".to_owned(), "MARKER-VENDOR-VALUE".into());
    usage
}

#[test]
fn the_duration_is_frozen_when_the_operation_is_finalized() {
    let mut observation = Observation::start();
    observation.finish(Outcome::Completed);
    let first = observation.elapsed();
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(
        observation.elapsed(),
        first,
        "a finalized observation read later reports the same duration"
    );
}

#[test]
fn the_first_outcome_wins() {
    let mut observation = Observation::start();
    observation.finish(Outcome::Failed("transport".to_owned()));
    observation.finish(Outcome::Completed);
    assert_eq!(
        observation.outcome(),
        Outcome::Failed("transport".to_owned()),
        "an error the stream recovered from is still what was first known"
    );
}

#[test]
fn an_unfinished_observation_is_abandoned() {
    assert_eq!(Observation::start().outcome(), Outcome::Abandoned);
}

#[test]
fn empty_deltas_are_not_visible_content() {
    let mut observation = Observation::start();
    observation.event(&StreamEvent::TextDelta {
        index: 0,
        text: String::new(),
    });
    observation.event(&StreamEvent::ReasoningDelta {
        index: 0,
        text: String::new(),
    });
    assert!(observation.first_text().is_none());
    assert!(observation.first_reasoning().is_none());
    assert_eq!(observation.text_chunk_count(), 0);
    assert_eq!(observation.reasoning_chunk_count(), 0);

    observation.event(&StreamEvent::TextDelta {
        index: 0,
        text: "now".to_owned(),
    });
    observation.event(&StreamEvent::ReasoningDelta {
        index: 0,
        text: "now".to_owned(),
    });
    assert!(observation.first_text().is_some());
    assert!(observation.first_reasoning().is_some());
    assert_eq!(observation.text_chunk_count(), 1);
    assert_eq!(observation.reasoning_chunk_count(), 1);
}

#[test]
fn a_refusal_is_not_text_but_is_visible() {
    let mut observation = Observation::start();
    observation.event(&StreamEvent::RefusalDelta {
        index: 0,
        text: "no".to_owned(),
    });
    assert!(
        observation.first_text().is_none(),
        "a refusal is its own part, not text"
    );
    assert!(observation.first_refusal().is_some());
}

#[test]
fn no_gap_is_not_a_zero_gap() {
    let observation = Observation::start();
    assert_eq!(
        observation.max_gap(),
        None,
        "an absence of intervals is not an interval of zero"
    );
}

#[test]
fn the_finish_reasons_are_bounded_and_keep_repeats() {
    let mut observation = Observation::start();
    for _ in 0..3 {
        observation.event(&StreamEvent::Finish(FinishReason::Stop));
    }
    for _ in 0..20 {
        observation.event(&StreamEvent::Finish(FinishReason::Length));
    }
    let reasons = observation.finish_reasons();
    assert_eq!(reasons.len(), 8, "the count is bounded");
    assert_eq!(&reasons[..3], ["stop", "stop", "stop"]);
    assert_eq!(
        reasons.iter().filter(|reason| *reason == "length").count(),
        5
    );
}

#[test]
fn the_debug_prints_no_provider_data() {
    let mut observation = Observation::start();
    observation.event(&StreamEvent::Usage(usage()));
    observation.event(&StreamEvent::ResponseMetadata {
        http_status: Some(429),
        retry_count: Some(2),
        resolved_model: Some("MARKER-MODEL-2".to_owned()),
        provider_request_id: Some("MARKER-REQUEST-3".to_owned()),
        provider_response_id: Some("MARKER-RESPONSE-4".to_owned()),
        provider_conversation_id: None,
    });
    observation.event(&StreamEvent::Finish(FinishReason::Other(
        "MARKER-REASON-5".to_owned(),
    )));
    observation.finish(Outcome::Failed("MARKER-ERROR-6".to_owned()));
    let rendered = format!("{observation:?}");
    for marker in [
        "MARKER-VENDOR-1",
        "MARKER-VENDOR-VALUE",
        "MARKER-MODEL-2",
        "MARKER-REQUEST-3",
        "MARKER-RESPONSE-4",
        "MARKER-REASON-5",
        "MARKER-ERROR-6",
    ] {
        assert!(!rendered.contains(marker), "`{marker}` in {rendered}");
    }
    // What it may print: what was measured, and that metadata exists.
    assert!(rendered.contains("event_count"), "{rendered}");
    assert!(rendered.contains("429"), "{rendered}");
    assert!(rendered.contains("resolved_model: true"), "{rendered}");
}

#[test]
fn the_usage_is_the_last_snapshot_not_the_sum() {
    let mut observation = Observation::start();
    let mut first = Usage::default();
    first.input_tokens = Some(1000);
    first.output_tokens = Some(50);
    let mut second = Usage::default();
    second.input_tokens = Some(1000);
    second.output_tokens = Some(150);
    observation.event(&StreamEvent::Usage(first));
    observation.event(&StreamEvent::Usage(second));
    let usage = observation.usage().expect("usage");
    assert_eq!(usage.input_tokens, Some(1000), "not 2000");
    assert_eq!(usage.output_tokens, Some(150), "not 200");
}
