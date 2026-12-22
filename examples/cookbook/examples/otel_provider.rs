//! Host-configured OpenTelemetry SDK providers with local in-memory exporters.
//!
//! ```sh
//! cargo run --manifest-path examples/cookbook/Cargo.toml --example otel_provider
//! ```
//!
//! The example is offline and deterministic. Norte accepts handles created by
//! the host; it does not install providers or manage exporter shutdown.

use std::{error::Error, sync::Arc};

use futures_util::StreamExt;
use norte::testing::{ScriptedModel, model};
use norte::{
    Layer, LayerContext, LayerStack, Message, Model, ModelContinuation, ModelRequest, StreamEvent,
};
use opentelemetry::InstrumentationScope;
use opentelemetry::global::BoxedTracer;
use opentelemetry::metrics::MeterProvider;
use opentelemetry::trace::TracerProvider;
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let scope = InstrumentationScope::builder(norte::otel::SCOPE)
        .with_version(norte::otel::SCOPE_VERSION)
        .build();
    let spans = InMemorySpanExporter::default();
    let traces = SdkTracerProvider::builder()
        .with_simple_exporter(spans.clone())
        .build();
    let metric_exporter = InMemoryMetricExporter::default();
    let meters = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(metric_exporter.clone()).build())
        .build();
    let tracer = BoxedTracer::new(Box::new(traces.tracer_with_scope(scope.clone())));
    let meter = meters.meter_with_scope(scope);
    let telemetry = norte::otel::Telemetry::new(tracer, &meter, norte::otel::OtelConfig::new());
    let layer = norte::otel::OtelLayer::new(telemetry);
    let stack = LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);

    let scripted = ScriptedModel::new(model("cookbook", "otel-scripted"))
        .turn_text("This result is synthetic; telemetry export is real.");
    let request = ModelRequest::new(
        scripted.reference().clone(),
        vec![Message::user("Run one deterministic telemetry sample.")],
    );
    let context = LayerContext {
        correlation: norte::id::CorrelationId::new(),
        turn: 1,
    };
    let mut stream = stack
        .run(&context, request, &ModelContinuation { model: &scripted })
        .await?;
    while let Some(event) = stream.next().await {
        if let StreamEvent::TextDelta { text, .. } = event? {
            print!("{text}");
        }
    }
    println!();

    traces.force_flush()?;
    meters.force_flush()?;
    let exported_spans = spans.get_finished_spans()?;
    let exported_metrics = metric_exporter.get_finished_metrics()?;
    let metric_count = exported_metrics
        .iter()
        .flat_map(|resource| resource.scope_metrics())
        .flat_map(|scope| scope.metrics())
        .count();
    println!("exported {} span(s)", exported_spans.len());
    for span in exported_spans {
        println!("span: {} status={:?}", span.name, span.status);
    }
    println!("exported {metric_count} metric instrument(s)");

    traces.shutdown()?;
    meters.shutdown()?;
    Ok(())
}
