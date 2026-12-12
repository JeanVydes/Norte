use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use norte_core::{
    Continuation, FinishReason, Layer, LayerContext, LayerStack, Message, ModelId, ModelRef,
    ModelRequest, ModelStream, ProviderId, Result, SessionId, StreamEvent, Usage,
};
use norte_otel::{OtelConfig, OtelLayer, Telemetry};
use opentelemetry::InstrumentationScope;
use opentelemetry::global::BoxedTracer;
use opentelemetry::metrics::MeterProvider;
use opentelemetry::trace::TracerProvider;
use opentelemetry_sdk::error::{OTelSdkError, OTelSdkResult};
use opentelemetry_sdk::metrics::exporter::PushMetricExporter;
use opentelemetry_sdk::metrics::{
    InMemoryMetricExporter, PeriodicReader, SdkMeterProvider, Temporality, data::ResourceMetrics,
};
use opentelemetry_sdk::trace::{
    BatchSpanProcessor, InMemorySpanExporter, SdkTracerProvider, SpanData, SpanExporter,
};

const EVENTS: usize = 18;
const MEMORY_RUNS: usize = 150;
const FAULT_RUNS: usize = 12;
const WARMUP_RUNS: usize = 5;
const SLOW_EXPORT: Duration = Duration::from_millis(2);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExportMode {
    Slow,
    Fail,
}

#[derive(Debug)]
struct LocalSpanExporter {
    mode: ExportMode,
    exported: Arc<AtomicUsize>,
    failed: Arc<AtomicUsize>,
}

impl SpanExporter for LocalSpanExporter {
    async fn export(&self, spans: Vec<SpanData>) -> OTelSdkResult {
        self.exported.fetch_add(spans.len(), Ordering::Relaxed);
        if self.mode == ExportMode::Slow {
            std::thread::sleep(SLOW_EXPORT);
        }
        if self.mode == ExportMode::Fail {
            self.failed.fetch_add(spans.len(), Ordering::Relaxed);
            Err(OTelSdkError::InternalFailure(
                "synthetic local trace exporter failure".to_owned(),
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Debug)]
struct LocalMetricExporter {
    mode: ExportMode,
    exported: Arc<AtomicUsize>,
    failed: Arc<AtomicUsize>,
}

impl PushMetricExporter for LocalMetricExporter {
    async fn export(&self, metrics: &ResourceMetrics) -> OTelSdkResult {
        let points = metrics
            .scope_metrics()
            .flat_map(|scope| scope.metrics())
            .count();
        self.exported.fetch_add(points, Ordering::Relaxed);
        if self.mode == ExportMode::Slow {
            std::thread::sleep(SLOW_EXPORT);
        }
        if self.mode == ExportMode::Fail {
            self.failed.fetch_add(points, Ordering::Relaxed);
            Err(OTelSdkError::InternalFailure(
                "synthetic local metric exporter failure".to_owned(),
            ))
        } else {
            Ok(())
        }
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
        Ok(())
    }

    fn temporality(&self) -> Temporality {
        Temporality::Cumulative
    }
}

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

struct BenchmarkCase {
    stack: LayerStack,
    traces: Option<SdkTracerProvider>,
    meters: Option<SdkMeterProvider>,
    memory_spans: Option<InMemorySpanExporter>,
    memory_metrics: Option<InMemoryMetricExporter>,
    exported_spans: Arc<AtomicUsize>,
    failed_spans: Arc<AtomicUsize>,
    exported_metrics: Arc<AtomicUsize>,
    failed_metrics: Arc<AtomicUsize>,
}

impl BenchmarkCase {
    fn uninstrumented() -> Self {
        Self::new(None)
    }

    fn in_memory() -> Self {
        Self::new(Some(None))
    }

    fn exporter(mode: ExportMode) -> Self {
        Self::new(Some(Some(mode)))
    }

    fn new(mode: Option<Option<ExportMode>>) -> Self {
        let exported_spans = Arc::new(AtomicUsize::new(0));
        let failed_spans = Arc::new(AtomicUsize::new(0));
        let exported_metrics = Arc::new(AtomicUsize::new(0));
        let failed_metrics = Arc::new(AtomicUsize::new(0));
        let Some(export_mode) = mode else {
            return Self {
                stack: LayerStack::default(),
                traces: None,
                meters: None,
                memory_spans: None,
                memory_metrics: None,
                exported_spans,
                failed_spans,
                exported_metrics,
                failed_metrics,
            };
        };

        let memory_spans = export_mode.is_none().then(InMemorySpanExporter::default);
        let memory_metrics = export_mode.is_none().then(InMemoryMetricExporter::default);
        let traces = match export_mode {
            None => SdkTracerProvider::builder()
                .with_simple_exporter(memory_spans.as_ref().cloned().unwrap_or_default())
                .build(),
            Some(ExportMode::Slow) => SdkTracerProvider::builder()
                .with_span_processor(
                    BatchSpanProcessor::builder(LocalSpanExporter {
                        mode: ExportMode::Slow,
                        exported: Arc::clone(&exported_spans),
                        failed: Arc::clone(&failed_spans),
                    })
                    .build(),
                )
                .build(),
            Some(mode) => SdkTracerProvider::builder()
                .with_simple_exporter(LocalSpanExporter {
                    mode,
                    exported: Arc::clone(&exported_spans),
                    failed: Arc::clone(&failed_spans),
                })
                .build(),
        };
        let meters = match export_mode {
            None => SdkMeterProvider::builder()
                .with_reader(
                    PeriodicReader::builder(memory_metrics.as_ref().cloned().unwrap_or_default())
                        .build(),
                )
                .build(),
            Some(mode) => SdkMeterProvider::builder()
                .with_reader(
                    PeriodicReader::builder(LocalMetricExporter {
                        mode,
                        exported: Arc::clone(&exported_metrics),
                        failed: Arc::clone(&failed_metrics),
                    })
                    .build(),
                )
                .build(),
        };
        let scope = InstrumentationScope::builder(norte_otel::SCOPE)
            .with_version(norte_otel::SCOPE_VERSION)
            .build();
        let tracer = traces.tracer_with_scope(scope.clone());
        let meter = meters.meter_with_scope(scope);
        let telemetry = Telemetry::new(
            BoxedTracer::new(Box::new(tracer)),
            &meter,
            OtelConfig::new(),
        );
        let layer = OtelLayer::new(telemetry);
        Self {
            stack: LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]),
            traces: Some(traces),
            meters: Some(meters),
            memory_spans,
            memory_metrics,
            exported_spans,
            failed_spans,
            exported_metrics,
            failed_metrics,
        }
    }

    fn span_count(&self) -> usize {
        self.memory_spans
            .as_ref()
            .and_then(|exporter| exporter.get_finished_spans().ok())
            .map_or_else(
                || self.exported_spans.load(Ordering::Relaxed),
                |spans| spans.len(),
            )
    }

    fn metric_count(&self) -> usize {
        self.memory_metrics
            .as_ref()
            .and_then(|exporter| exporter.get_finished_metrics().ok())
            .map_or_else(
                || self.exported_metrics.load(Ordering::Relaxed),
                |resources| {
                    resources
                        .iter()
                        .flat_map(|resource| resource.scope_metrics())
                        .flat_map(|scope| scope.metrics())
                        .count()
                },
            )
    }

    fn flush(&self) -> (Duration, bool) {
        let started = Instant::now();
        let trace_ok = self
            .traces
            .as_ref()
            .is_none_or(|provider| provider.force_flush().is_ok());
        let meter_ok = self
            .meters
            .as_ref()
            .is_none_or(|provider| provider.force_flush().is_ok());
        (started.elapsed(), trace_ok && meter_ok)
    }

    fn shutdown(&self) -> (Duration, bool) {
        let started = Instant::now();
        let trace_ok = self
            .traces
            .as_ref()
            .is_none_or(|provider| provider.shutdown().is_ok());
        let meter_ok = self
            .meters
            .as_ref()
            .is_none_or(|provider| provider.shutdown().is_ok());
        (started.elapsed(), trace_ok && meter_ok)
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
            session: SessionId::new(),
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
    let failed_spans = case.failed_spans.load(Ordering::Relaxed);
    let failed_metrics = case.failed_metrics.load(Ordering::Relaxed);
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
