//! Reading the metrics an in-memory SDK collected, for the tests that check
//! them.
//!
//! It is a module of its own so a test binary that only reads spans does not
//! carry metric types it never uses: each test binary is its own crate, and the
//! shared support is split by responsibility like the crate it tests.

use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};

use super::sdk::TestTelemetry;

impl TestTelemetry {
    /// The metrics collected so far, by their name.
    ///
    /// The provider's own reader collects them: the measurements a
    /// synchronous instrument recorded are aggregated when the reader is asked
    /// for them, which is what an exporter would do.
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
///
/// Not every test binary reads every field: each is its own crate, and a
/// privacy case reads the attributes while a value case reads the value.
#[allow(dead_code)]
pub struct MetricSnapshot {
    pub name: String,
    pub unit: String,
    pub points: Vec<Point>,
}

/// One data point: its attributes and its value.
#[allow(dead_code)]
pub struct Point {
    pub attributes: Vec<(String, String)>,
    pub value: f64,
    pub count: u64,
}
