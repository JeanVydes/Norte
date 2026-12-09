//! A response body as a stream of `SSE` events.
//!
//! The transport hands back the head and the raw body; this turns the body into
//! events, attaches the head's metadata to the first one, and keeps the parser's
//! bound. It is the one place both entry points share: the client that sent the
//! request, and an adapter that opened the connection itself.
//!
//! A wire that is not framed as `SSE` says so on its profile
//! ([`StreamFraming`]), and then the body is read as newline-delimited `JSON` or
//! as a bare `JSON` sequence: the same events, without the `data:` prefix.

use std::collections::VecDeque;
use std::sync::Arc;

use futures_util::StreamExt;
use norte_core::Result;

use crate::limit::read_bounded;
use crate::port::HttpResponse;
use crate::sse::json::JsonDecoder;
use crate::sse::{SseDecoder, SseEvent, SseStream};
use crate::status::status_error;
use crate::transport::parse_retry_after;
use crate::{StreamFraming, VendorProfile};

/// What every event of one response carries: the head's metadata.
#[derive(Clone, Copy)]
struct Head {
    status: u16,
    retry_count: u32,
}

impl Head {
    fn of(response: &HttpResponse) -> Self {
        Self {
            status: response.head.status,
            retry_count: response.head.retry_count,
        }
    }

    /// Attaches the metadata to `event`, once: the first event carries it, and a
    /// later one does not repeat it.
    fn attach(self, event: &mut SseEvent, attached: &mut bool, request_id: Option<&str>) {
        if *attached {
            return;
        }
        event.response_status = Some(self.status);
        event.transport_retries = Some(self.retry_count);
        event.request_id = request_id.map(ToOwned::to_owned);
        *attached = true;
    }

    /// The event a stream with no event of its own still yields, so its
    /// metadata is never lost.
    fn empty_event(self, request_id: Option<&str>) -> SseEvent {
        SseEvent {
            response_status: Some(self.status),
            transport_retries: Some(self.retry_count),
            request_id: request_id.map(ToOwned::to_owned),
            ..SseEvent::default()
        }
    }
}

/// How a body is framed, read from the profile's quirks.
fn framing(profile: Option<&VendorProfile>) -> StreamFraming {
    profile
        .and_then(|profile| {
            profile.quirks().iter().find_map(|quirk| match quirk {
                crate::Quirk::StreamFraming(framing) => Some(*framing),
                _ => None,
            })
        })
        .unwrap_or(StreamFraming::Sse)
}

/// Decodes `response`'s body as events of the framing `profile` declares.
///
/// The status, retry count and request id of the head are attached to the first
/// event, so a consumer sees them even when the body carries no event of its
/// own: a fully empty stream still yields one event with the metadata.
pub fn decode_for(response: HttpResponse, profile: &VendorProfile) -> SseStream {
    decode_stream(response, framing(Some(profile)))
}

/// Decodes `response`'s body as `SSE` events.
/// The provider error for a non-success status, as the adapters have always
/// received it.
///
/// The transport hands over every status now, so the meaning is decided here,
/// once, by the protocol layer: the kind comes from the status and the vendor's
/// own code, the message from the body, and the delay from the `Retry-After`
/// header or the body's retry detail. A success is returned unchanged.
///
/// It is what a caller uses before decoding a body: an error body is not an
/// event stream, and decoding it as one would report a framing failure instead
/// of the vendor's message.
///
/// # Errors
///
/// Returns the provider error when the status is not a success, and whatever
/// reading the body returns when it fails while an error is being explained.
pub async fn check_status(response: HttpResponse) -> Result<HttpResponse> {
    let status = response.head.status;
    if (200..300).contains(&status) {
        return Ok(response);
    }
    let retry_after = response
        .head
        .header("retry-after")
        .and_then(parse_retry_after);
    let bytes = read_bounded(response).await.unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Err(status_error(status, &text, retry_after))
}

/// Decodes a response body as `SSE` events.
///
/// This is the framing on its own: it knows nothing of a vendor's quirks, and a
/// protocol whose stream is `SSE` (MCP, for one) reads its events with it.
pub fn decode(response: HttpResponse) -> SseStream {
    decode_stream(response, StreamFraming::Sse)
}

/// Decodes a response body as events of `framing`.
fn decode_stream(response: HttpResponse, framing: StreamFraming) -> SseStream {
    match framing {
        StreamFraming::Sse => decode_sse(response),
        other => decode_json(response, other),
    }
}

fn decode_sse(response: HttpResponse) -> SseStream {
    let head = Head::of(&response);
    let request_id = Arc::new(response.head.request_id.clone());
    Box::pin(futures_util::stream::unfold(
        Some((
            response.body,
            SseDecoder::new(),
            VecDeque::<Result<SseEvent>>::new(),
            false,
            request_id,
        )),
        move |state| async move {
            let (mut stream, mut decoder, mut pending, mut attached, request_id) = state?;
            loop {
                if let Some(event) = pending.pop_front() {
                    let mut event = match event {
                        Ok(event) => event,
                        Err(error) => return Some((Err(error), None)),
                    };
                    head.attach(&mut event, &mut attached, request_id.as_deref());
                    return Some((
                        Ok(event),
                        Some((stream, decoder, pending, attached, request_id)),
                    ));
                }
                match stream.next().await {
                    Some(Ok(bytes)) => pending.extend(decoder.push(&bytes)),
                    Some(Err(error)) => return Some((Err(error), None)),
                    None => {
                        if let Err(error) = decoder.finish() {
                            return Some((Err(error), None));
                        }
                        if !attached {
                            return Some((Ok(head.empty_event(request_id.as_deref())), None));
                        }
                        return None;
                    }
                }
            }
        },
    ))
}

/// Decodes `response`'s body as documents of a framing that is not `SSE`.
fn decode_json(response: HttpResponse, framing: StreamFraming) -> SseStream {
    let head = Head::of(&response);
    let request_id = Arc::new(response.head.request_id.clone());
    Box::pin(futures_util::stream::unfold(
        Some((
            response.body,
            JsonDecoder::new(),
            VecDeque::<Result<SseEvent>>::new(),
            false,
            request_id,
            framing,
        )),
        move |state| async move {
            let (mut stream, mut decoder, mut pending, mut attached, request_id, framing) = state?;
            loop {
                if let Some(event) = pending.pop_front() {
                    let mut event = match event {
                        Ok(event) => event,
                        Err(error) => return Some((Err(error), None)),
                    };
                    head.attach(&mut event, &mut attached, request_id.as_deref());
                    return Some((
                        Ok(event),
                        Some((stream, decoder, pending, attached, request_id, framing)),
                    ));
                }
                match stream.next().await {
                    Some(Ok(bytes)) => pending.extend(decoder.push(&bytes, framing)),
                    Some(Err(error)) => return Some((Err(error), None)),
                    None => {
                        if !attached {
                            return Some((Ok(head.empty_event(request_id.as_deref())), None));
                        }
                        return None;
                    }
                }
            }
        },
    ))
}
