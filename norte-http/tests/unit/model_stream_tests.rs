//! The shared pipeline: ordering, metadata, failure and truncation.

use futures_util::FutureExt;
use norte_core::{FinishReason, Usage};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::task::Poll;

use super::*;
use crate::{SseEvent, SseStream};

fn source(data: &[&str]) -> SseStream {
    Box::pin(stream::iter(
        data.iter()
            .map(|data| {
                Ok(SseEvent {
                    data: (*data).to_owned(),
                    ..SseEvent::default()
                })
            })
            .collect::<Vec<_>>(),
    ))
}

fn assert_truncated(result: Result<StreamEvent>) {
    let error = result.expect_err("EOF without Finish must fail");
    assert_eq!(error.provider_kind(), Some(ProviderErrorKind::Decode));
    assert!(error.to_string().contains("Finish"));
    assert!(error.to_string().contains("EOF"));
}

#[tokio::test]
async fn empty_eof_emits_one_decode_error() {
    let mut model = decode_model_stream(source(&[]), Ending::default(), |_| panic!("empty source"));
    assert_truncated(model.next().await.expect("EOF error"));
    assert!(model.next().await.is_none());
}

#[tokio::test]
async fn a_wire_that_ends_at_eof_accepts_it_without_a_finish() {
    let mut model = decode_model_stream(source(&[]), Ending::Eof, |_| panic!("no event to decode"));
    assert!(
        model.next().await.is_none(),
        "an EOF ending promises nothing more"
    );
}

#[tokio::test]
async fn partial_eof_preserves_events_then_emits_one_decode_error() {
    let expected = vec![
        StreamEvent::TextStart { index: 0 },
        StreamEvent::TextDelta {
            index: 0,
            text: "partial".to_owned(),
        },
    ];
    let batch = expected.clone();
    let mut model = decode_model_stream(
        source(&["ignored", "text"]),
        Ending::default(),
        move |event| {
            Ok(if event.data == "text" {
                batch.clone()
            } else {
                Vec::new()
            })
        },
    );
    for event in expected {
        assert_eq!(model.next().await.expect("event").expect("decoded"), event);
    }
    assert_truncated(model.next().await.expect("EOF error"));
    assert!(model.next().await.is_none());
}

#[tokio::test]
async fn finish_preserves_trailing_usage_in_and_after_its_batch() {
    let finish = StreamEvent::Finish(FinishReason::Stop);
    let usage = StreamEvent::Usage(Usage::default());
    let expected = vec![finish.clone(), usage.clone(), usage.clone()];
    let model = decode_model_stream(
        source(&["finish", "usage"]),
        Ending::default(),
        move |event| {
            Ok(if event.data == "finish" {
                vec![finish.clone(), usage.clone()]
            } else {
                vec![usage.clone()]
            })
        },
    );
    let actual: Vec<_> = model.collect().await;
    assert_eq!(
        actual
            .into_iter()
            .collect::<Result<Vec<_>>>()
            .expect("complete stream"),
        expected
    );
}

#[tokio::test]
async fn forwards_transport_metadata_before_vendor_events() {
    let sse: SseStream = Box::pin(stream::iter(vec![
        Ok(SseEvent {
            response_status: Some(200),
            transport_retries: Some(2),
            ..SseEvent::default()
        }),
        Ok(SseEvent {
            data: "finish".to_owned(),
            ..SseEvent::default()
        }),
    ]));
    let mut model = decode_model_stream(sse, Ending::default(), |_| {
        Ok(vec![StreamEvent::Finish(FinishReason::Stop)])
    });
    assert_eq!(
        model.next().await.expect("metadata").expect("ok"),
        StreamEvent::ResponseMetadata {
            http_status: Some(200),
            retry_count: Some(2),
            resolved_model: None,
            provider_request_id: None,
            provider_response_id: None,
            provider_conversation_id: None,
        }
    );
    assert_eq!(
        model.next().await.expect("finish").expect("ok"),
        StreamEvent::Finish(FinishReason::Stop)
    );
    assert!(model.next().await.is_none());
}

struct DropFlag(Arc<AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn first_failure_drops_source_without_polling_pending_tail() {
    for transport_failure in [true, false] {
        let dropped = Arc::new(AtomicBool::new(false));
        let polls = Arc::new(AtomicUsize::new(0));
        let guard = DropFlag(dropped.clone());
        let tail_polls = polls.clone();
        let error = || {
            Error::provider(ProviderError::new(
                ProviderErrorKind::ServerError,
                "first failure",
            ))
        };
        let first = if transport_failure {
            Err(error())
        } else {
            Ok(SseEvent::default())
        };
        let sse = stream::iter([first]).chain(stream::poll_fn(move |_| {
            let _keep_alive = &guard;
            tail_polls.fetch_add(1, Ordering::SeqCst);
            Poll::Pending
        }));
        let mut model = decode_model_stream(Box::pin(sse), Ending::default(), move |_| {
            assert!(!transport_failure, "transport errors bypass decode");
            Err(error())
        });
        let failure = model
            .next()
            .now_or_never()
            .expect("must not wait")
            .expect("failure event")
            .expect_err("first failure");
        assert_eq!(
            failure.provider_kind(),
            Some(ProviderErrorKind::ServerError)
        );
        assert!(failure.to_string().contains("first failure"));
        assert!(
            dropped.load(Ordering::SeqCst),
            "drop before yielding the error"
        );
        assert!(
            model
                .next()
                .now_or_never()
                .expect("must not wait")
                .is_none()
        );
        assert_eq!(polls.load(Ordering::SeqCst), 0);
    }
}
