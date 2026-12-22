//! Privacy: nothing sensitive reaches a span, a metric attribute or a Debug
//! representation.
//!
//! Every value here is a unique fictitious marker, shaped like the real thing:
//! a prompt, an answer, reasoning, a continuity payload, tool arguments and
//! results, a URL, an authorization header, an AWS session token and a provider
//! error body. The test asserts that none of them is exported, which is the
//! property the design promises: the instrumentation reads structure and
//! counters, never content.

// Only the SDK is read here: the cases are about what a span exports.
#[path = "support/metrics.rs"]
mod metrics;
#[path = "support/sdk.rs"]
mod sdk;

use sdk::TestTelemetry;

use std::fmt::Write as _;
use std::sync::Arc;

use futures_util::StreamExt;
use norte_core::{
    Continuation, CorrelationId, Layer, LayerContext, Message, ModelRequest, ModelStream, Result,
    StreamEvent,
};

const PROMPT: &str = "MARKER-PROMPT-7f3a";
const ANSWER: &str = "MARKER-ANSWER-9c1d";
const REASONING: &str = "MARKER-REASONING-5b2e";
const CONTINUITY: &str = "MARKER-CONTINUITY-4a8f";
const TOOL_ARGS: &str = "MARKER-TOOLARGS-2d6c";
const TOOL_RESULT: &str = "MARKER-TOOLRESULT-8e0b";
const URL: &str = "MARKER-URL-1a9e";
const AUTHORIZATION: &str = "MARKER-AUTH-6f4d";
const AWS_TOKEN: &str = "MARKER-AWSTOKEN-3c7b";
const PROVIDER_ERROR: &str = "MARKER-PROVIDERERROR-0e5a";

struct Sensitive;

#[async_trait::async_trait]
impl Continuation for Sensitive {
    async fn call(&self, _context: &LayerContext, _request: ModelRequest) -> Result<ModelStream> {
        let call = norte_core::CallId::new();
        let events = vec![
            Ok(StreamEvent::TextDelta {
                index: 0,
                text: ANSWER.to_owned(),
            }),
            Ok(StreamEvent::ReasoningDelta {
                index: 1,
                text: REASONING.to_owned(),
            }),
            Ok(StreamEvent::Continuity {
                index: 1,
                fragment: norte_core::ContinuityFragment::new(
                    norte_core::WireFamily::new("openai.chat")?,
                    norte_core::ContinuityScope::Any,
                    1,
                    norte_core::ContinuitySemantics::Replace,
                    CONTINUITY.as_bytes().to_vec(),
                ),
            }),
            Ok(StreamEvent::ToolCallStart {
                index: 2,
                call_id: call,
                name: "shell".to_owned(),
            }),
            Ok(StreamEvent::ToolCallDelta {
                index: 2,
                call_id: call,
                name: None,
                arguments: TOOL_ARGS.to_owned(),
            }),
            Ok(StreamEvent::Usage(norte_core::Usage::default())),
            Ok(StreamEvent::ResponseMetadata {
                http_status: Some(200),
                retry_count: Some(0),
                resolved_model: Some("gpt-5-2025".to_owned()),
                provider_request_id: Some("req-public".to_owned()),
                provider_response_id: Some("resp-public".to_owned()),
                provider_conversation_id: None,
            }),
            Ok(StreamEvent::Finish(norte_core::FinishReason::Stop)),
        ];
        Ok(Box::pin(futures_util::stream::iter(events)))
    }
}

#[tokio::test]
async fn no_marker_reaches_a_span_or_a_metric() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new().with_provider_name("openai"));
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let model = norte_core::ModelRef::new("openai".parse()?, "gpt-5".parse()?);
    let request = ModelRequest::new(model, vec![Message::user(PROMPT)]);
    let context = LayerContext {
        correlation: CorrelationId::new(),
        turn: 1,
    };
    let stream = stack.run(&context, request, &Sensitive).await?;
    let _: Vec<_> = stream.collect().await;

    let spans = sdk.spans();
    let metrics = sdk.metrics();
    let mut rendered = String::new();
    for span in &spans {
        let _ = write!(rendered, "{} {:?} ", span.name, span.status);
        for attribute in &span.attributes {
            rendered.push_str(attribute.key.as_str());
            rendered.push('=');
            rendered.push_str(&attribute.value.to_string());
            rendered.push(' ');
        }
    }
    for metric in &metrics {
        rendered.push_str(&metric.name);
        rendered.push(' ');
        for (key, value) in metric.points.iter().flat_map(|point| &point.attributes) {
            rendered.push_str(key);
            rendered.push('=');
            rendered.push_str(value);
            rendered.push(' ');
        }
    }
    for marker in [
        PROMPT,
        ANSWER,
        REASONING,
        CONTINUITY,
        TOOL_ARGS,
        TOOL_RESULT,
        URL,
        AUTHORIZATION,
        AWS_TOKEN,
        PROVIDER_ERROR,
    ] {
        assert!(
            !rendered.contains(marker),
            "`{marker}` reached the telemetry: {rendered}"
        );
    }
    // What the host allowed is there, and it is not content.
    assert!(
        rendered.contains("gen_ai.response.id=resp-public"),
        "{rendered}"
    );
    Ok(())
}

#[tokio::test]
async fn a_provider_error_body_is_not_an_attribute() -> Result<()> {
    struct Failing;

    #[async_trait::async_trait]
    impl Continuation for Failing {
        async fn call(
            &self,
            _context: &LayerContext,
            _request: ModelRequest,
        ) -> Result<ModelStream> {
            Err(norte_core::Error::provider(norte_core::ProviderError::new(
                norte_core::ProviderErrorKind::InvalidRequest,
                PROVIDER_ERROR,
            )))
        }
    }

    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let model = norte_core::ModelRef::new("openai".parse()?, "gpt-5".parse()?);
    let request = ModelRequest::new(model, vec![Message::user(PROMPT)]);
    let context = LayerContext {
        correlation: CorrelationId::new(),
        turn: 1,
    };
    let Err(error) = stack.run(&context, request, &Failing).await else {
        panic!("the continuation fails")
    };
    // The host still gets the provider's message...
    assert!(error.to_string().contains(PROVIDER_ERROR), "{error}");
    // ...but the span carries the bounded class, not the body.
    let spans = sdk.spans();
    let rendered = format!("{:?}", spans[0]);
    assert!(!rendered.contains(PROVIDER_ERROR), "{rendered}");
    assert!(rendered.contains("invalidrequest"), "{rendered}");
    Ok(())
}

#[test]
fn the_telemetry_types_debug_no_secret() {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let rendered = format!("{:?}", sdk.telemetry);
    assert!(!rendered.contains("secret"), "{rendered}");
}
