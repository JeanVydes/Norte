//! A benchmark of the wrapper's own overhead, by hand: no exporter, no network,
//! a scripted stream of small deltas, and the same script with and without the
//! instrumentation.
//!
//! It is an example rather than a criterion benchmark because the numbers it
//! reports are indicative: what it measures is the cost of observing one
//! event, which is a few counters and a clock read, not a claim about a host.
//! Run it with `cargo run -p norte-otel --example overhead --release`.
//!
//! It reports every term of its own arithmetic (runs, warmup, events per run,
//! total events) so the per-event figure can be recomputed from the output, and
//! separates a no-op observer from an active one: the first is the wrapper's
//! cost, the second adds what recording an event costs.
//!
//! What it does not measure is the OpenTelemetry SDK: no tracer, no meter and
//! no exporter run here, so the figures are the wrapper's and the observation's
//! own cost, never the cost of exporting telemetry.

use std::hint::black_box;

use futures_util::StreamExt;
use norte_core::{FinishReason, StreamEvent, Usage};
use norte_otel::{InstrumentedStream, Observation};

/// How many timed runs are averaged.
const RUNS: u32 = 20;
/// How many untimed runs run first, to fill the caches.
const WARMUP: u32 = 3;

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

/// How many events one run carries.
fn events_per_run() -> u32 {
    u32::try_from(script().len()).unwrap_or(u32::MAX)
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

async fn noop() -> usize {
    let stream = InstrumentedStream::new(
        futures_util::stream::iter(script()),
        |_: &mut Observation, _: &std::result::Result<StreamEvent, norte_core::Error>| {},
        |_: &Observation| {},
    );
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

/// Runs one future to completion on the standard no-op waker, which is enough
/// for a stream of ready items.
fn futures_executor_run(
    mut future: std::pin::Pin<Box<dyn std::future::Future<Output = usize>>>,
) -> usize {
    use std::task::{Context, Poll, Waker};
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// The mean cost of one event, in nanoseconds, from a total over `RUNS` runs.
fn per_event(total: std::time::Duration, events: u32) -> f64 {
    total.as_secs_f64() / f64::from(RUNS) / f64::from(events) * 1e9
}

fn main() {
    for _ in 0..WARMUP {
        futures_executor_run(Box::pin(plain()));
        futures_executor_run(Box::pin(noop()));
        futures_executor_run(Box::pin(observed()));
    }
    let events = events_per_run();
    let plain = measure(RUNS, || Box::pin(plain()));
    let noop = measure(RUNS, || Box::pin(noop()));
    let observed = measure(RUNS, || Box::pin(observed()));
    let total_events = u64::from(RUNS).saturating_mul(u64::from(events));
    let plain_ns = per_event(plain, events);
    let noop_ns = per_event(noop, events);
    let observed_ns = per_event(observed, events);
    println!("runs: {RUNS} timed, {WARMUP} warmup");
    println!("events per run: {events}, total timed events: {total_events}");
    println!("plain:    {plain:?} over {RUNS} runs, {plain_ns:.0} ns/event");
    println!("no-op:    {noop:?} over {RUNS} runs, {noop_ns:.0} ns/event (the wrapper alone)");
    println!(
        "observed: {observed:?} over {RUNS} runs, {observed_ns:.0} ns/event (an event observed)"
    );
    println!(
        "overhead: {:+.0} ns/event for the wrapper, {:+.0} ns/event for the observation, {:.1}% relative",
        noop_ns - plain_ns,
        observed_ns - noop_ns,
        (observed_ns - plain_ns) / plain_ns * 100.0
    );
}
