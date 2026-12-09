//! Where a span goes: the HTTP call made inside an inference belongs to its trace.

use std::sync::Arc;

use norte_core::{Continuation, Layer, LayerContext, ModelRequest, ModelStream, Result};
use norte_http::HttpTransport;

use super::shared::*;
use crate::support::scripted::ScriptedTransport;

#[tokio::test]
async fn the_http_span_is_a_child_of_the_inference_span() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let inner = ScriptedTransport::streaming(&["one"]);
    let scripted = inner.clone();
    let transport: Arc<dyn HttpTransport> = Arc::new(norte_otel::OtelTransport::new(
        Arc::new(inner),
        sdk.telemetry.clone(),
    ));
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let stream = stack
        .run(&context(), request()?, &CallsHttp { transport })
        .await
        .expect("forwarded");
    let _: Vec<_> = stream.collect().await;

    let spans = sdk.spans();
    let inference = spans
        .iter()
        .find(|span| span.name.starts_with("chat"))
        .expect("the inference span");
    let http = spans
        .iter()
        .find(|span| span.name == "POST")
        .expect("the http span");
    assert_eq!(
        http.parent_span_id,
        inference.span_context.span_id(),
        "the transport call happens inside the inference context"
    );
    assert_eq!(
        http.span_context.trace_id(),
        inference.span_context.trace_id(),
        "one trace"
    );
    assert_eq!(
        scripted.requests().len(),
        1,
        "the continuation sent exactly one request"
    );
    Ok(())
}

// A continuation that calls the transport, as an adapter does.
struct CallsHttp {
    transport: Arc<dyn HttpTransport>,
}

#[async_trait::async_trait]
impl Continuation for CallsHttp {
    async fn call(&self, _context: &LayerContext, _request: ModelRequest) -> Result<ModelStream> {
        let request = crate::support::scripted::request()?;
        let response = self.transport.send(request).await?;
        let mut body = response.body;
        while body.next().await.is_some() {}
        Ok(Box::pin(futures_util::stream::iter(vec![Ok(finish())])))
    }
}
