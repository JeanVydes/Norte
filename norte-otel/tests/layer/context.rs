//! Where a span goes, and when: the HTTP call made inside an inference belongs
//! to its trace, and so does a span a stream opens lazily while it is polled.

use std::sync::Arc;

use futures_util::StreamExt;
use norte_core::{Continuation, Layer, LayerContext, ModelRequest, ModelStream, Result};
use norte_http::HttpTransport;
use opentelemetry::trace::{Span, TraceContextExt, Tracer};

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

/// A continuation whose stream opens a child span only when it is polled, as a
/// lazy decoder does: the context has to travel into `poll_next`, not only
/// around the opening future.
struct LazyChild {
    tracer: Arc<std::sync::Mutex<opentelemetry::global::BoxedTracer>>,
    seen: Arc<std::sync::Mutex<Vec<(opentelemetry::TraceId, opentelemetry::SpanId)>>>,
}

impl futures_core::Stream for LazyChildStream {
    type Item = Result<norte_core::StreamEvent>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        let Some((tracer, seen)) = self.opened.take() else {
            return std::task::Poll::Ready(None);
        };
        let parent = opentelemetry::Context::current();
        let Ok(tracer) = tracer.lock() else {
            return std::task::Poll::Ready(None);
        };
        let span = tracer
            .span_builder("lazy child")
            .start_with_context(&*tracer, &parent);
        let span_context = span.span_context().clone();
        if let Ok(mut seen) = seen.lock() {
            seen.push((span_context.trace_id(), span_context.span_id()));
        }
        parent.with_span(span).span().end();
        std::task::Poll::Ready(Some(Ok(finish())))
    }
}

/// What a lazily polled stream opens its child span with: the tracer it was
/// given, and where it records the span it opened.
type Opened = (
    Arc<std::sync::Mutex<opentelemetry::global::BoxedTracer>>,
    Arc<std::sync::Mutex<Vec<(opentelemetry::TraceId, opentelemetry::SpanId)>>>,
);

struct LazyChildStream {
    opened: Option<Opened>,
}

#[async_trait::async_trait]
impl Continuation for LazyChild {
    async fn call(&self, _context: &LayerContext, _request: ModelRequest) -> Result<ModelStream> {
        Ok(Box::pin(LazyChildStream {
            opened: Some((Arc::clone(&self.tracer), Arc::clone(&self.seen))),
        }))
    }
}

#[tokio::test]
async fn a_span_opened_while_polling_belongs_to_the_operation() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let continuation = LazyChild {
        tracer: Arc::new(std::sync::Mutex::new(sdk.child_tracer())),
        seen: Arc::clone(&seen),
    };
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let stream = stack
        .run(&context(), request()?, &continuation)
        .await
        .expect("forwarded");
    let _: Vec<_> = stream.collect().await;

    let spans = sdk.spans();
    let inference = spans
        .iter()
        .find(|span| span.name.starts_with("chat"))
        .expect("the inference span");
    let child = spans
        .iter()
        .find(|span| span.name == "lazy child")
        .expect("the span opened during polling");
    assert_eq!(
        child.parent_span_id,
        inference.span_context.span_id(),
        "a span opened in poll_next is a child of the operation"
    );
    assert_eq!(
        child.span_context.trace_id(),
        inference.span_context.trace_id()
    );
    let seen = seen.lock().map(|seen| seen.clone()).unwrap_or_default();
    assert_eq!(seen.len(), 1, "the child was opened once");
    assert_eq!(seen[0].0, inference.span_context.trace_id());
    Ok(())
}

#[tokio::test]
async fn the_callers_context_is_restored_after_polling() -> Result<()> {
    let outer = TestTelemetry::new(norte_otel::OtelConfig::new());
    let outer_tracer = outer.telemetry.tracer();
    let outer_span = outer_tracer
        .span_builder("outer")
        .start_with_context(outer_tracer, &opentelemetry::Context::current());
    let outer_context = opentelemetry::Context::current().with_span(outer_span);
    let expected = outer_context.span().span_context().trace_id();

    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let continuation = LazyChild {
        tracer: Arc::new(std::sync::Mutex::new(sdk.child_tracer())),
        seen: Arc::clone(&seen),
    };
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = norte_core::LayerStack::new(vec![Arc::new(layer) as Arc<dyn Layer>]);
    let _guard = outer_context.attach();
    let stream = stack
        .run(&context(), request()?, &continuation)
        .await
        .expect("forwarded");
    let _: Vec<_> = stream.collect().await;
    assert_eq!(
        opentelemetry::Context::current()
            .span()
            .span_context()
            .trace_id(),
        expected,
        "the caller's context is the one left attached"
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_operations_keep_their_own_trace() -> Result<()> {
    let sdk = TestTelemetry::new(norte_otel::OtelConfig::new());
    let layer = norte_otel::OtelLayer::new(sdk.telemetry.clone());
    let stack = Arc::new(norte_core::LayerStack::new(vec![
        Arc::new(layer) as Arc<dyn Layer>
    ]));
    let one = {
        let stack = Arc::clone(&stack);
        tokio::spawn(async move {
            let stream = stack
                .run(
                    &context(),
                    request()?,
                    &Fixed {
                        events: || vec![Ok(finish())],
                    },
                )
                .await?;
            let _: Vec<_> = stream.collect().await;
            Ok::<_, norte_core::Error>(())
        })
    };
    let two = {
        let stack = Arc::clone(&stack);
        tokio::spawn(async move {
            let stream = stack
                .run(
                    &context(),
                    request()?,
                    &Fixed {
                        events: || vec![Ok(finish())],
                    },
                )
                .await?;
            let _: Vec<_> = stream.collect().await;
            Ok::<_, norte_core::Error>(())
        })
    };
    let (one, two) = tokio::join!(one, two);
    one.expect_err_or_ok()?;
    two.expect_err_or_ok()?;
    let spans = sdk.spans();
    let inference: Vec<_> = spans
        .iter()
        .filter(|span| span.name.starts_with("chat"))
        .collect();
    assert_eq!(inference.len(), 2);
    assert_ne!(
        inference[0].span_context.trace_id(),
        inference[1].span_context.trace_id(),
        "two operations are two traces"
    );
    Ok(())
}

/// A joined task's answer, unwrapped for the test.
trait ExpectErrOrOk {
    fn expect_err_or_ok(self) -> Result<()>;
}

impl ExpectErrOrOk for std::result::Result<Result<()>, tokio::task::JoinError> {
    fn expect_err_or_ok(self) -> Result<()> {
        match self {
            Ok(answer) => answer,
            Err(error) => Err(norte_core::Error::Other(error.to_string())),
        }
    }
}
