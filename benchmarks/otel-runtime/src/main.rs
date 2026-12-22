use std::time::{Duration, Instant};

use futures_util::StreamExt;
use norte_core::{
    Continuation, FinishReason, LayerContext, Message, ModelId, ModelRef, ModelRequest,
    ModelStream, ProviderId, Result, CorrelationId, StreamEvent, Usage,
};

mod providers;
use providers::{BenchmarkCase, ExportMode};

const EVENTS: usize = 18;
const MEMORY_RUNS: usize = 150;
const FAULT_RUNS: usize = 12;
const WARMUP_RUNS: usize = 5;

struct FixedResponse;

#[async_trait::async_trait]
impl Continuation for FixedResponse {
    async fn call(&self, _context: &LayerContext, _request: ModelRequest) -> Result<ModelStream> {
        let mut events = Vec::with_capacity(EVENTS);
        for index in 0..EVENTS - 2 {
            events.push(Ok(StreamEvent::TextDelta {
                index: 0,
                text: format!("synthetic fragment {index}"),
            }));
        }
        let mut usage = Usage::default();
        usage.input_tokens = Some(96);
        usage.output_tokens = Some(24);
        events.push(Ok(StreamEvent::Usage(usage)));
        events.push(Ok(StreamEvent::Finish(FinishReason::Stop)));
        Ok(Box::pin(futures_util::stream::iter(events)))
    }
}

#[derive(Clone, Copy)]
struct Summary {
    median: Duration,
    p95: Duration,
}

async fn measure(case: &BenchmarkCase, runs: usize) -> Result<Summary> {
    let continuation = FixedResponse;
    let mut samples = Vec::with_capacity(runs);
    for turn in 0..runs {
        let model = ModelRef::new(ProviderId::new("benchmark")?, ModelId::new("local-stream")?);
        let request =
            ModelRequest::new(model, vec![Message::user("synthetic OTel pipeline sample")]);
        let context = LayerContext {
            correlation: CorrelationId::new(),
            turn: u64::try_from(turn).unwrap_or(u64::MAX),
        };
        let started = Instant::now();
        let mut stream = case.stack.run(&context, request, &continuation).await?;
        let mut received = 0_usize;
        while stream.next().await.transpose()?.is_some() {
            received = received.saturating_add(1);
        }
        if received != EVENTS {
            return Err(norte_core::Error::Other(
                "benchmark stream event count mismatch".to_owned(),
            ));
        }
        samples.push(started.elapsed());
    }
    samples.sort_unstable();
    let last = samples.len().saturating_sub(1);
    let median = samples.get(samples.len() / 2).copied().unwrap_or_default();
    let p95 = samples
        .get(last.saturating_mul(95) / 100)
        .copied()
        .unwrap_or_default();
    Ok(Summary { median, p95 })
}

async fn run_case(label: &str, case: BenchmarkCase, runs: usize) -> Result<()> {
    let _ = measure(&case, WARMUP_RUNS).await?;
    let measured = measure(&case, runs).await?;
    let (flush_time, flush_ok) = case.flush();
    let exported_spans = case.span_count();
    let exported_metrics = case.metric_count();
    let failed_spans = case.failed_span_count();
    let failed_metrics = case.failed_metric_count();
    let inference_ok = !measure(&case, 1).await.is_err();
    let (shutdown_time, shutdown_ok) = case.shutdown();
    println!(
        "case={label} runs={runs} events_per_run={EVENTS} median_us={:.2} p95_us={:.2} flush_us={} flush_ok={flush_ok} spans={exported_spans} metrics={exported_metrics} failed_spans={failed_spans} failed_metrics={failed_metrics} inference_after_flush={inference_ok} shutdown_us={} shutdown_ok={shutdown_ok}",
        measured.median.as_secs_f64() * 1e6,
        measured.p95.as_secs_f64() * 1e6,
        flush_time.as_micros(),
        shutdown_time.as_micros(),
    );
    if exported_spans == 0 && label != "no-instrumentation" {
        return Err(norte_core::Error::Other(
            "SDK exporter received no spans".to_owned(),
        ));
    }
    if exported_metrics == 0 && label != "no-instrumentation" {
        return Err(norte_core::Error::Other(
            "SDK metric reader exported no measurements".to_owned(),
        ));
    }
    if label == "failing-local-exporter" && (flush_ok || shutdown_ok) {
        return Err(norte_core::Error::Other(
            "SDK did not surface the injected exporter failure".to_owned(),
        ));
    }
    if !inference_ok {
        return Err(norte_core::Error::Other(
            "telemetry exporter failure propagated into inference".to_owned(),
        ));
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    println!("otel_sdk=0.33.1 export_mode=local in_memory_and_fault_injected=true");
    run_case(
        "no-instrumentation",
        BenchmarkCase::uninstrumented(),
        MEMORY_RUNS,
    )
    .await?;
    run_case("in-memory-sdk", BenchmarkCase::in_memory(), MEMORY_RUNS).await?;
    run_case(
        "slow-batch-local-exporter",
        BenchmarkCase::exporter(ExportMode::Slow),
        FAULT_RUNS,
    )
    .await?;
    run_case(
        "failing-local-exporter",
        BenchmarkCase::exporter(ExportMode::Fail),
        FAULT_RUNS,
    )
    .await?;
    Ok(())
}
