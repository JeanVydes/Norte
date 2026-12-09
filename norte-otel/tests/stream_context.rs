//! What one poll of the wrapper does: attach the operation's context for the
//! poll of the source only, pass backpressure through, and leave the caller's
//! context attached around the callbacks that follow.

use std::task::Poll;

use futures_util::{StreamExt, stream};
use norte_otel::{InstrumentedStream, Observation};

/// Two distinct context values, to tell the caller's from the operation's.
#[derive(Clone, Copy, Debug)]
struct Marker;
#[derive(Clone, Copy, Debug)]
struct Other;

#[tokio::test]
async fn the_callbacks_run_in_the_callers_context() {
    // The operation's context is attached for the poll of the source only: the
    // observation and finalization that follow it see the caller's, so an
    // exporter running there is not silently inside the operation.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = seen.clone();
    let finished = seen.clone();
    let outer = opentelemetry::Context::new().with_value(Marker);
    let operation = opentelemetry::Context::new().with_value(Other);
    let _guard = outer.attach();
    let source = stream::iter(vec![1]);
    let wrapper = InstrumentedStream::new(
        source,
        move |_: &mut Observation, _: &i32| {
            if let Ok(mut seen) = observed.lock() {
                seen.push(opentelemetry::Context::current().get::<Other>().is_some());
            }
        },
        move |_: &Observation| {
            if let Ok(mut seen) = finished.lock() {
                seen.push(opentelemetry::Context::current().get::<Other>().is_some());
            }
        },
    )
    .with_context(operation);
    let _: Vec<_> = wrapper.collect().await;
    let seen = seen.lock().map(|seen| seen.clone()).unwrap_or_default();
    assert_eq!(
        seen,
        vec![false, false],
        "neither callback saw the operation's context"
    );
}

#[tokio::test]
async fn a_backpressured_poll_stays_pending() {
    // The source is pending until the test releases it: the wrapper must pass
    // that on instead of draining the source eagerly.
    let released = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = released.clone();
    let source = stream::poll_fn(move |_| {
        if flag.load(std::sync::atomic::Ordering::SeqCst) {
            Poll::Ready(Some(1))
        } else {
            Poll::Pending
        }
    });
    let mut wrapper = InstrumentedStream::new(
        source,
        |_: &mut Observation, _: &i32| {},
        |_: &Observation| {},
    );
    let pending = futures_util::poll!(wrapper.next());
    assert!(matches!(pending, Poll::Pending));
    released.store(true, std::sync::atomic::Ordering::SeqCst);
    let item = wrapper.next().await;
    assert_eq!(item, Some(1));
}
