//! Remote trace propagation into a request's headers, off unless the host
//! turns it on.
//!
//! It writes the `W3C` `traceparent` (and `tracestate` when the context has
//! one) of the current span, and nothing else: no baggage, no session id, no
//! prompt, no credential. Baggage is the host's data and a provider is a third
//! party, so it is never sent implicitly.
//!
//! The headers are added to the request's profile clone before the inner
//! transport builds and signs its own request, which is what makes them
//! compatible with `SigV4`: they are part of what gets signed, not added
//! afterwards.

use opentelemetry::Context;
use opentelemetry::trace::TraceContextExt;

/// Whether a request carries the trace context of the span that made it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Propagation {
    /// No header is added, the default.
    #[default]
    Disabled,
    /// `traceparent` (and `tracestate`) of the current context.
    TraceContext,
}

/// Adds the trace context headers of `context` to `headers`.
///
/// An existing `traceparent` is replaced, never duplicated: two of them would
/// be contradictory, and a header set by the host is not the one this span
/// describes.
pub(super) fn inject(context: &Context, headers: &mut std::collections::BTreeMap<String, String>) {
    let span_context = context.span().span_context().clone();
    if !span_context.is_valid() {
        return;
    }
    let trace_id = span_context.trace_id();
    let span_id = span_context.span_id();
    let flags = if span_context.is_sampled() {
        "01"
    } else {
        "00"
    };
    headers.insert(
        "traceparent".to_owned(),
        format!("00-{trace_id}-{span_id}-{flags}"),
    );
    let trace_state = context.span().span_context().trace_state().header();
    if !trace_state.is_empty() {
        headers.insert("tracestate".to_owned(), trace_state);
    }
}
