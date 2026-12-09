//! The harness the layer cases share: a real layer, a fixed continuation and the
//! helpers that read the exported telemetry back.

use std::sync::Arc;

use futures_util::StreamExt;
use norte_core::{
    Continuation, Layer, LayerContext, Message, ModelRequest, ModelStream, Result, SessionId,
    StreamEvent, Usage,
};

// The names a case file uses without importing them itself: the harness brings
// the SDK handle, the stream and the core types it asserts on.
pub(super) use crate::support::sdk::TestTelemetry;
pub(super) use futures_util::StreamExt as _;

/// A continuation that answers with `events`, as the model below the stack
/// would.
///
/// The events are a factory, not a value: a `StreamEvent` is not `Clone` (it
/// may hold opaque continuity bytes), so each call builds its own.
pub(super) struct Fixed {
    pub(super) events: fn() -> Vec<std::result::Result<StreamEvent, norte_core::Error>>,
}

#[async_trait::async_trait]
impl Continuation for Fixed {
    async fn call(&self, _context: &LayerContext, _request: ModelRequest) -> Result<ModelStream> {
        Ok(Box::pin(futures_util::stream::iter((self.events)())))
    }
}

pub(super) fn request() -> Result<ModelRequest> {
    let model = "openai/gpt-5".parse()?;
    let mut request = ModelRequest::new(model, vec![Message::user("hello")]);
    request.params.max_output_tokens = Some(256);
    request.params.temperature = Some(0.2);
    Ok(request)
}

pub(super) fn context() -> LayerContext {
    LayerContext {
        session: SessionId::new(),
        turn: 3,
    }
}

/// Runs the stack of one layer around `events`, reading every event to the end.
pub(super) async fn run(
    sdk: &TestTelemetry,
    events: fn() -> Vec<std::result::Result<StreamEvent, norte_core::Error>>,
) -> Result<Vec<std::result::Result<StreamEvent, norte_core::Error>>> {
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let continuation = Fixed { events };
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let stream = stack.run(&context(), request()?, &continuation).await?;
    Ok(stream.collect().await)
}

pub(super) fn finish() -> StreamEvent {
    StreamEvent::Finish(norte_core::FinishReason::Stop)
}

/// One usage snapshot; `Usage` is non-exhaustive outside its crate, so it is
/// built field by field.
pub(super) fn usage(input: u64, output: u64) -> Usage {
    let mut usage = Usage::default();
    usage.input_tokens = Some(input);
    usage.output_tokens = Some(output);
    usage
}
