//! What the host configures: the reasoning level it asked for and the session id it may add.

use std::sync::Arc;

use norte_core::Layer;

use super::shared::*;
use norte_core::Result;

#[tokio::test]
async fn the_reasoning_level_is_the_neutral_one() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let mut request = request()?;
    request.reasoning = norte_core::ReasoningRequest::Effort(norte_core::ReasoningEffort::High);
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let continuation = Fixed {
        events: || vec![Ok(finish())],
    };
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let stream = stack
        .run(&context(), request, &continuation)
        .await
        .expect("forwarded");
    let _: Vec<_> = stream.collect().await;
    let spans = sdk.spans();
    assert!(
        spans[0]
            .attributes
            .iter()
            .any(|kv| kv.key.as_str() == "gen_ai.request.reasoning.level"
                && kv.value.to_string() == "high")
    );
    Ok(())
}

#[tokio::test]
async fn the_session_id_is_opt_in() -> Result<()> {
    for enabled in [false, true] {
        let sdk = TestTelemetry::new(norte_otel::OtelConfig::new().with_session_id(enabled));
        let context = context();
        let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
        let continuation = Fixed {
            events: || vec![Ok(finish())],
        };
        let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
        let stream = stack
            .run(&context, request()?, &continuation)
            .await
            .expect("forwarded");
        let _: Vec<_> = stream.collect().await;
        let spans = sdk.spans();
        let id = spans[0]
            .attributes
            .iter()
            .find(|kv| kv.key.as_str() == "gen_ai.conversation.id")
            .map(|kv| kv.value.to_string());
        assert_eq!(id.is_some(), enabled, "session id is the host's choice");
        if enabled {
            assert_eq!(
                id.as_deref(),
                Some(context.correlation.to_string().as_str())
            );
        }
    }
    Ok(())
}
