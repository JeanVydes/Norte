//! A benchmark of the wrapper's own overhead, by hand: no exporter, no network,
//! a scripted stream of small deltas, and the same script with and without the
//! instrumentation.
//!
//! It is an example rather than a criterion benchmark because the numbers it
//! reports are indicative: what it measures is the cost of observing one
//! event, which is a few counters and a clock read, not a claim about a host.
//! Run it with `cargo run -p norte-otel --example overhead --release`.

use std::hint::black_box;

use futures_util::StreamExt;
use norte_core::{FinishReason, StreamEvent, Usage};
use norte_otel::{InstrumentedStream, Observation};

fn script() -> Vec<std::result::Result<StreamEvent, norte_core::Error>> {
    let mut events = Vec::with_capacity(12_000);
    for index in 0..10_000u32 {
        events.push(Ok(StreamEvent::TextDelta {
            index: 0,
            text: format!("fragment {index}"),
        }));
    }
    for output in 0..1_000u64 {
        let mut usage = Usage::default();
        usage.input_tokens = Some(1_000);
        usage.output_tokens = Some(output);
        events.push(Ok(StreamEvent::Usage(usage)));
    }
    events.push(Ok(StreamEvent::Finish(FinishReason::Stop)));
    events
}

async fn plain() -> usize {
    let stream = futures_util::stream::iter(script());
    let mut stream = stream;
    let mut count: usize = 0;
    while stream.next().await.is_some() {
        count = count.saturating_add(1);
    }
    count
}

async fn observed() -> usize {
    let stream = InstrumentedStream::new(
        futures_util::stream::iter(script()),
        |observation: &mut Observation,
         item: &std::result::Result<StreamEvent, norte_core::Error>| {
            if let Ok(event) = item {
                observation.event(event);
            }
        },
        |_: &Observation| {},
    );
    let mut stream = stream;
    let mut count: usize = 0;
    while stream.next().await.is_some() {
        count = count.saturating_add(1);
    }
    count
}

fn measure(
    runs: u32,
    body: impl Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = usize>>>,
) -> std::time::Duration {
    let mut total = std::time::Duration::ZERO;
    for _ in 0..runs {
        let started = std::time::Instant::now();
        let counted = futures_executor_run(body());
        total = total.saturating_add(started.elapsed());
        black_box(counted);
    }
    total
}

/// Runs one future to completion on a minimal no-op waker, which is enough for
/// a stream of ready items.
fn futures_executor_run(
    mut future: std::pin::Pin<Box<dyn std::future::Future<Output = usize>>>,
) -> usize {
    use std::task::{Context, Poll, Wake, Waker};
    struct Noop;
    impl Wake for Noop {
        fn wake(self: std::sync::Arc<Self>) {}
    }
    let waker = Waker::from(std::sync::Arc::new(Noop));
    let mut context = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

fn main() {
    let runs = 20;
    let plain = measure(runs, || Box::pin(plain()));
    let observed = measure(runs, || Box::pin(observed()));
    let per_event =
        |total: std::time::Duration| total.as_secs_f64() / f64::from(runs) / 11_001.0 * 1e9;
    println!("events per run: 11001");
    println!(
        "plain:    {plain:?} total, {:.0} ns/event",
        per_event(plain)
    );
    println!(
        "observed: {observed:?} total, {:.0} ns/event",
        per_event(observed)
    );
    println!(
        "overhead: {:+.0} ns/event",
        per_event(observed) - per_event(plain)
    );
}
