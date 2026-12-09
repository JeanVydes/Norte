//! An in-memory OpenTelemetry SDK for the tests: a tracer and a meter whose
//! exported spans and metrics can be read back.
//!
//! The crate under test never depends on the SDK; the tests do, because a
//! telemetry test that only reads `stdout` verifies nothing. What is checked
//! here is the exported data: the span names, attributes, parentage and metric
//! values a collector would receive.

use opentelemetry::InstrumentationScope;
use opentelemetry::global::BoxedTracer;
use opentelemetry::metrics::Meter;
use opentelemetry::trace::TracerProvider;
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SpanData};

use norte_otel::Telemetry;

/// The scope every instrument of the crate is created under.
fn scope() -> InstrumentationScope {
    InstrumentationScope::builder(norte_otel::SCOPE)
        .with_version(norte_otel::SCOPE_VERSION)
        .build()
}

/// One host's telemetry, with the readers that hold what was recorded.
pub struct TestTelemetry {
    pub telemetry: Telemetry,
    spans: InMemorySpanExporter,
    pub(crate) metrics: InMemoryMetricExporter,
    pub(crate) meters: SdkMeterProvider,
}

impl TestTelemetry {
    /// A telemetry under a fresh in-memory SDK, with `config`.
    pub fn new(config: norte_otel::OtelConfig) -> Self {
        let spans = InMemorySpanExporter::default();
        let traces = SdkTracerProvider::builder()
            .with_simple_exporter(spans.clone())
            .build();
        // A periodic reader whose period never elapses in a test: the
        // exporter is read on demand with `force_flush`, which is what an
        // exporter would do when its interval came.
        let metrics = InMemoryMetricExporter::default();
        let meters = SdkMeterProvider::builder()
            .with_reader(PeriodicReader::builder(metrics.clone()).build())
            .build();
        let span_tracer = traces.tracer_with_scope(scope());
        let meter: Meter =
            opentelemetry::metrics::MeterProvider::meter_with_scope(&meters, scope());
        Self {
            telemetry: Telemetry::new(BoxedTracer::new(Box::new(span_tracer)), &meter, config),
            spans,
            metrics,
            meters,
        }
    }

    /// The spans exported so far.
    pub fn spans(&self) -> Vec<SpanData> {
        self.spans.get_finished_spans().unwrap_or_default()
    }
}
