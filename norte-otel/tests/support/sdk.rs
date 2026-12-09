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
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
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
    metrics: InMemoryMetricExporter,
    meters: SdkMeterProvider,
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

    /// The metrics collected so far, by their name.
    ///
    /// The provider's own reader collects them: the measurements a synchronous
    /// instrument recorded are aggregated when the reader is asked for them,
    /// which is what an exporter would do.
    pub fn metrics(&self) -> Vec<MetricSnapshot> {
        let mut collected = Vec::new();
        if self.meters.force_flush().is_err() {
            return collected;
        }
        let Ok(reports) = self.metrics.get_finished_metrics() else {
            return collected;
        };
        for data in &reports {
            for scope in data.scope_metrics() {
                for metric in scope.metrics() {
                    collected.push(snapshot(metric));
                }
            }
        }
        collected
    }
}

fn snapshot(metric: &opentelemetry_sdk::metrics::data::Metric) -> MetricSnapshot {
    let mut points = Vec::new();
    match metric.data() {
        AggregatedMetrics::F64(data) => match data {
            MetricData::Histogram(histogram) => {
                for point in histogram.data_points() {
                    points.push(Point {
                        attributes: attributes(point.attributes()),
                        value: point.sum(),
                        count: point.count(),
                    });
                }
            }
            MetricData::Sum(sum) => {
                for point in sum.data_points() {
                    points.push(Point {
                        attributes: attributes(point.attributes()),
                        value: point.value(),
                        count: 1,
                    });
                }
            }
            _ => {}
        },
        AggregatedMetrics::U64(data) => {
            if let MetricData::Sum(sum) = data {
                for point in sum.data_points() {
                    points.push(Point {
                        attributes: attributes(point.attributes()),
                        value: u64_value(point.value()),
                        count: 1,
                    });
                }
            }
        }
        AggregatedMetrics::I64(_) => {}
    }
    MetricSnapshot {
        name: metric.name().to_owned(),
        unit: metric.unit().to_owned(),
        points,
    }
}

fn u64_value(value: u64) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

fn attributes<'a>(
    attributes: impl Iterator<Item = &'a opentelemetry::KeyValue>,
) -> Vec<(String, String)> {
    attributes
        .map(|kv| (kv.key.as_str().to_owned(), kv.value.to_string()))
        .collect()
}

/// One metric's name, unit and data points, as exported.
pub struct MetricSnapshot {
    pub name: String,
    pub unit: String,
    pub points: Vec<Point>,
}

impl MetricSnapshot {}

/// One data point: its attributes and its value.
pub struct Point {
    pub attributes: Vec<(String, String)>,
    pub value: f64,
    pub count: u64,
}
