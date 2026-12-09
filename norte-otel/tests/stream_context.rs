//! The context a stream wrapper carries: attached for the poll of the source
//! only, and never left attached around the callbacks that follow it.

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
