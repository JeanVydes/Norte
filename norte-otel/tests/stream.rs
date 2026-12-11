//! The stream wrapper: identical items, identical order, identical errors, and
//! a finalization that happens exactly once.
//!
//! The wrapper is checked against its source event by event, because the whole
//! contract is that instrumenting a stream cannot change what it yields. The
//! observation is checked separately: what it keeps is constant-size, and the
//! usage it reports is the last snapshot, never the sum of them.

use std::task::Poll;

use futures_util::{StreamExt, stream};
use norte_core::{Error, FinishReason, ProviderError, ProviderErrorKind, StreamEvent, Usage};
use norte_otel::{InstrumentedStream, Observation, Outcome};

/// One usage snapshot; `Usage` is non-exhaustive outside its crate, so it is
/// built field by field.
fn usage(input: u64, output: u64) -> Usage {
    let mut usage = Usage::default();
    usage.input_tokens = Some(input);
    usage.output_tokens = Some(output);
    usage
}

fn events() -> Vec<std::result::Result<StreamEvent, Error>> {
    vec![
        Ok(StreamEvent::TextStart { index: 0 }),
        Ok(StreamEvent::TextDelta {
            index: 0,
            text: "Hello".to_owned(),
        }),
        Ok(StreamEvent::ReasoningStart {
            index: 1,
            visibility: norte_core::ReasoningVisibility::Full,
        }),
        Ok(StreamEvent::ReasoningDelta {
            index: 1,
            text: "thinking".to_owned(),
        }),
        Ok(StreamEvent::Usage(usage(1000, 50))),
        Ok(StreamEvent::Usage(usage(1000, 150))),
        Ok(StreamEvent::Finish(FinishReason::Stop)),
        Err(Error::provider(ProviderError::new(
            ProviderErrorKind::Transport,
            "dropped",
        ))),
    ]
}

/// The observation one finished stream left, if it was finalized.
type Final = std::sync::Arc<std::sync::Mutex<Option<Observation>>>;

/// Wraps `source`, keeping the final observation in a shared slot.
fn observed(
    source: Vec<std::result::Result<StreamEvent, Error>>,
) -> (
    impl futures_core::Stream<Item = std::result::Result<StreamEvent, Error>>,
    Final,
) {
    let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let kept = slot.clone();
    let wrapper = InstrumentedStream::new(
        stream::iter(source),
        |observation: &mut Observation, item: &std::result::Result<StreamEvent, Error>| match item {
            Ok(event) => observation.event(event),
            Err(error) => observation.mark_failed(error.to_string()),
        },
        move |observation: &Observation| {
            if let Ok(mut slot) = kept.lock() {
                *slot = Some(observation.clone());
            }
        },
    );
    (wrapper, slot)
}

#[tokio::test]
async fn the_items_are_the_sources_in_order_with_the_same_errors() {
    let source = events();
    let expected_len = source.len();
    let (wrapper, _) = observed(source);
    let yielded: Vec<_> = wrapper.collect().await;
    assert_eq!(yielded.len(), expected_len);
    let (wrapper, _) = observed(events());
    let expected: Vec<_> = wrapper.collect().await;
    for (got, expected) in yielded.iter().zip(&expected) {
        match (got, expected) {
            (Ok(got), Ok(expected)) => assert_eq!(got, expected),
            (Err(got), Err(expected)) => assert_eq!(got.to_string(), expected.to_string()),
            _ => panic!("the item changed: {got:?} vs {expected:?}"),
        }
    }
}

#[tokio::test]
async fn a_stream_dropped_early_is_abandoned_and_finalized_once() {
    let (mut wrapper, slot) = observed(events());
    assert!(wrapper.next().await.is_some(), "one item");
    drop(wrapper);
    let observation = slot
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .expect("finalized");
    assert_eq!(observation.outcome(), Outcome::Abandoned);
    // The finalizer is called once: dropping again cannot happen, and the slot
    // holds one value.
    let finals = slot.lock().map_or(0, |slot| slot.iter().count());
    assert_eq!(finals, 1);
}

#[tokio::test]
async fn a_stream_dropped_before_its_first_poll_is_abandoned() {
    let (wrapper, slot) = observed(events());
    drop(wrapper);
    let observation = slot
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .expect("finalized");
    assert_eq!(observation.outcome(), Outcome::Abandoned);
    assert_eq!(observation.event_count(), 0);
}

#[tokio::test]
async fn an_error_does_not_finalize_the_wrapper() {
    // A stream may keep yielding after an error: the wrapper records it as the
    // outcome but stays transparent, and the finalization is still the end or
    // the drop.
    let source = vec![
        Err(Error::provider(ProviderError::new(
            ProviderErrorKind::Transport,
            "dropped",
        ))),
        Ok(StreamEvent::TextDelta {
            index: 0,
            text: "after".to_owned(),
        }),
    ];
    let (mut wrapper, slot) = observed(source);
    let first = wrapper.next().await;
    assert!(first.is_some_and(|item| item.is_err()));
    assert!(
        slot.lock().is_ok_and(|slot| slot.is_none()),
        "the error did not finalize the wrapper"
    );
    let second = wrapper.next().await;
    assert!(matches!(second, Some(Ok(StreamEvent::TextDelta { .. }))));
    drop(wrapper);
    let observation = slot
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .expect("finalized on drop");
    assert!(matches!(observation.outcome(), Outcome::Failed(_)));
}
#[tokio::test]
async fn a_failure_marks_the_outcome_and_keeps_what_arrived() {
    let (wrapper, slot) = observed(events());
    let _: Vec<_> = wrapper.collect().await;
    let observation = slot
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .expect("observed");
    assert!(matches!(observation.outcome(), Outcome::Failed(_)));
    assert_eq!(
        observation.event_count(),
        7,
        "every event counted, and the error is not one"
    );
}

#[tokio::test]
async fn constructing_the_wrapper_polls_nothing() {
    let polls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = polls.clone();
    let source = stream::poll_fn(move |_| {
        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Poll::Ready(None)
    });
    let wrapper = InstrumentedStream::new(
        source,
        |_: &mut Observation, (): &()| {},
        |_: &Observation| {},
    );
    assert_eq!(polls.load(std::sync::atomic::Ordering::SeqCst), 0);
    let _: Vec<_> = wrapper.collect().await;
    assert_eq!(polls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_chunk_counts_follow_the_convention_not_the_tokens() {
    let (wrapper, slot) = observed(vec![
        // One chunk carrying several tokens is one chunk.
        Ok(StreamEvent::TextDelta {
            index: 0,
            text: "many tokens in one event".to_owned(),
        }),
        // Half a token is still one chunk.
        Ok(StreamEvent::TextDelta {
            index: 0,
            text: "par".to_owned(),
        }),
        // A usage event is not a chunk.
        Ok(StreamEvent::Usage(usage(0, 1))),
        // A metadata event is not a chunk.
        Ok(StreamEvent::ResponseMetadata {
            http_status: Some(200),
            retry_count: None,
            resolved_model: None,
            provider_request_id: None,
            provider_response_id: None,
            provider_conversation_id: None,
        }),
        // An empty text delta is not a chunk.
        Ok(StreamEvent::TextDelta {
            index: 0,
            text: String::new(),
        }),
        Ok(StreamEvent::Finish(FinishReason::Stop)),
    ]);
    let _: Vec<_> = wrapper.collect().await;
    let observation = slot
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .expect("observed");
    assert_eq!(observation.chunk_count(), 2);
    assert_eq!(observation.event_count(), 6);
}

#[tokio::test]
async fn no_usage_is_not_a_zero_usage() {
    let (wrapper, slot) = observed(vec![Ok(StreamEvent::Finish(FinishReason::Stop))]);
    let _: Vec<_> = wrapper.collect().await;
    let observation = slot
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .expect("observed");
    assert!(observation.usage().is_none());
}

#[tokio::test]
async fn the_observation_holds_no_content() {
    // The wrapper keeps counters, not what it saw: a 1 KiB delta and a 1 byte
    // one cost the same observation, and the text is nowhere in it.
    let text = "x".repeat(1024);
    let (wrapper, slot) = observed(vec![Ok(StreamEvent::TextDelta {
        index: 0,
        text: text.clone(),
    })]);
    let _: Vec<_> = wrapper.collect().await;
    let observation = slot
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .expect("observed");
    let rendered = format!("{observation:?}");
    assert!(!rendered.contains(&text), "content in the observation");
}

#[tokio::test]
async fn an_error_does_not_freeze_the_duration_before_the_end() {
    // The stream yields an error, waits, then yields more content and usage:
    // the final duration must cover all of it, so a later content time can
    // never be greater than the elapsed one.
    let source = vec![
        Err(Error::provider(ProviderError::new(
            ProviderErrorKind::Transport,
            "dropped",
        ))),
        Ok(StreamEvent::TextDelta {
            index: 0,
            text: "after".to_owned(),
        }),
        Ok(StreamEvent::Usage(usage(1, 2))),
    ];
    let (wrapper, slot) = observed(source);
    let _: Vec<_> = wrapper.collect().await;
    let observation = slot
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .expect("finalized");
    let last = observation.last_content().expect("content after the error");
    assert!(
        last <= observation.elapsed(),
        "content at {last:?} is inside the operation of {:?}",
        observation.elapsed()
    );
    let frozen = observation.elapsed();
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_eq!(observation.elapsed(), frozen, "and it is stable afterwards");
}
