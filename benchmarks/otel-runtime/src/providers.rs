use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

use norte_core::{Layer, LayerStack};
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

const SLOW_EXPORT: Duration = Duration::from_millis(2);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ExportMode {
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

pub(super) struct BenchmarkCase {
    pub(super) stack: LayerStack,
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
    pub(super) fn uninstrumented() -> Self {
        Self::new(None)
    }

    pub(super) fn in_memory() -> Self {
        Self::new(Some(None))
    }

    pub(super) fn exporter(mode: ExportMode) -> Self {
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

    pub(super) fn span_count(&self) -> usize {
        self.memory_spans
            .as_ref()
            .and_then(|exporter| exporter.get_finished_spans().ok())
            .map_or_else(
                || self.exported_spans.load(Ordering::Relaxed),
                |spans| spans.len(),
            )
    }

    pub(super) fn metric_count(&self) -> usize {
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

    pub(super) fn failed_span_count(&self) -> usize {
        self.failed_spans.load(Ordering::Relaxed)
    }

    pub(super) fn failed_metric_count(&self) -> usize {
        self.failed_metrics.load(Ordering::Relaxed)
    }

    pub(super) fn flush(&self) -> (Duration, bool) {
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

    pub(super) fn shutdown(&self) -> (Duration, bool) {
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
