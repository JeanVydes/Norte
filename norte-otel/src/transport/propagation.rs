//! Remote trace propagation into a request's headers, off unless the host
//! turns it on.
//!
//! It writes the `W3C` `traceparent` (and `tracestate` when the context has
//! one) of the current span, and nothing else: no baggage, no session id, no
//! prompt, no credential. Baggage is the host's data and a provider is a third
//! party, so it is never sent implicitly.
//!
//! The headers are added to the request before the inner transport builds and
//! signs its own request, which is what makes them compatible with `SigV4`:
//! they are part of what gets signed, not added afterwards.
//!
//! Header names are case-insensitive, so every existing spelling of
//! `traceparent` and `tracestate` is removed before the new context is written:
//! a `Traceparent` left beside a `traceparent` would be two contradictory
//! contexts, and a `tracestate` from an older context would describe a trace
//! this request is not part of.

use norte_core::Result;
use norte_types::Headers;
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

/// The two header names propagation owns, in any spelling.
const OWNED: [&str; 2] = ["traceparent", "tracestate"];

/// Adds the trace context headers of `context` to `headers`.
///
/// Nothing is written when the context's span is invalid: a header with no
/// trace is worse than no header. When it is valid, every existing spelling of
/// the two owned headers is removed first, and `tracestate` is written only if
/// the new context has one.
///
/// # Errors
///
/// Returns an error when a header name or value is not valid for `HTTP`, which
/// a trace id and a trace state from this crate never are not.
pub(super) fn inject(context: &Context, headers: &mut Headers) -> Result<()> {
    let span_context = context.span().span_context().clone();
    if !span_context.is_valid() {
        return Ok(());
    }
    let kept: Vec<(String, Vec<String>)> = headers
        .iter()
        .filter(|(name, _)| {
            !OWNED
                .iter()
                .any(|owned| name.as_str().eq_ignore_ascii_case(owned))
        })
        .map(|(name, values)| (name.as_str().to_owned(), values.to_vec()))
        .collect();
    *headers = Headers::new();
    for (name, values) in kept {
        for value in values {
            headers.append(name.clone(), value)?;
        }
    }
    // The version, the two ids and the flags byte: the standard representation,
    // so a flag this crate does not interpret is not lost.
    let flags = span_context.trace_flags().to_u8();
    headers.append(
        "traceparent",
        format!(
            "00-{}-{}-{flags:02x}",
            span_context.trace_id(),
            span_context.span_id()
        ),
    )?;
    let trace_state = span_context.trace_state().header();
    if !trace_state.is_empty() {
        headers.append("tracestate", trace_state)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers() -> Headers {
        let mut headers = Headers::new();
        headers.append("Traceparent", "00-host").expect("header");
        headers.append("tracestate", "host=1").expect("header");
        headers.append("authorization", "kept").expect("header");
        headers
    }

    #[test]
    fn an_invalid_context_writes_nothing() {
        let mut headers = headers();
        inject(&Context::new(), &mut headers).expect("inject");
        assert_eq!(
            headers.iter().count(),
            3,
            "nothing added, nothing removed: {headers:?}"
        );
        assert_eq!(headers.get("Traceparent"), Some("00-host"));
        assert_eq!(headers.get("tracestate"), Some("host=1"));
    }

    #[test]
    fn a_valid_context_owns_both_headers() {
        let span_context = opentelemetry::trace::SpanContext::new(
            opentelemetry::TraceId::from(0xabc_u128),
            opentelemetry::SpanId::from(0xdef_u64),
            opentelemetry::TraceFlags::SAMPLED,
            true,
            opentelemetry::trace::TraceState::default(),
        );
        let context = Context::new().with_remote_span_context(span_context);
        let mut headers = headers();
        inject(&context, &mut headers).expect("inject");
        assert_eq!(
            headers.get("traceparent"),
            Some("00-00000000000000000000000000000abc-0000000000000def-01")
        );
        assert_eq!(
            headers.get("tracestate"),
            None,
            "the new context has none, so the old one is gone: {headers:?}"
        );
        assert_eq!(headers.get("authorization"), Some("kept"));
        assert_eq!(
            headers
                .iter()
                .filter(|(name, _)| name.as_str().eq_ignore_ascii_case("traceparent"))
                .count(),
            1
        );
    }
}
