//! Usage metrics retain reported values and keep absent counters absent.

use norte_core::{Error, Result, StreamEvent};

use super::shared::*;

fn partially_reported_usage_events() -> Vec<std::result::Result<StreamEvent, Error>> {
    let mut reported = norte_core::Usage::default();
    reported.input_tokens = Some(120);
    reported.cache_read_tokens = Some(80);
    reported.cache_write_tokens = Some(10);
    reported.reasoning_tokens = Some(15);
    vec![Ok(StreamEvent::Usage(reported)), Ok(finish())]
}

#[tokio::test]
async fn partially_reported_usage_records_only_the_reported_counters() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let _ = run(&sdk, partially_reported_usage_events).await?;

    let metrics = sdk.metrics();
    for (name, expected) in [
        ("input_tokens", 120.0),
        ("cache_read.input_tokens", 80.0),
        ("cache_write.input_tokens", 10.0),
        ("reasoning.output_tokens", 15.0),
    ] {
        let metric_name = format!("gen_ai.client.inference.usage.{name}");
        let point = metrics
            .iter()
            .find(|metric| metric.name == metric_name)
            .and_then(|metric| metric.points.first())
            .ok_or_else(|| Error::Codec(format!("missing reported counter `{name}`")))?;
        assert_eq!(point.value, expected, "{name} is recorded once");
        assert_eq!(point.count, 1, "{name} is recorded once");
    }
    assert!(
        !metrics
            .iter()
            .any(|metric| metric.name == "gen_ai.client.inference.usage.output_tokens"),
        "unknown output usage is not inferred from reasoning tokens"
    );
    Ok(())
}
