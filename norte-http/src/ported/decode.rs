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

use crate::port::HttpResponse;
use crate::sse::json::JsonDecoder;
use crate::sse::{SseDecoder, SseEvent, SseStream};
use crate::{StreamFraming, VendorProfile};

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
    match framing(Some(profile)) {
        StreamFraming::Sse => decode(response),
        other => decode_json(response, other),
    }
}

/// Decodes `response`'s body as `SSE` events.
pub fn decode(response: HttpResponse) -> SseStream {
    let status = response.head.status;
    let retry_count = response.head.retry_count;
    let provider_request_id = Arc::new(response.head.request_id.clone());
    Box::pin(futures_util::stream::unfold(
        Some((
            response.body,
            SseDecoder::new(),
            VecDeque::<Result<SseEvent>>::new(),
            false,
            provider_request_id,
        )),
        move |state| async move {
            let (mut stream, mut decoder, mut pending, mut attached, request_id) = state?;
            loop {
                if let Some(event) = pending.pop_front() {
                    let mut event = match event {
                        Ok(event) => event,
                        Err(error) => return Some((Err(error), None)),
                    };
                    if !attached {
                        event.response_status = Some(status);
                        event.transport_retries = Some(retry_count);
                        event.request_id.clone_from(request_id.as_ref());
                        attached = true;
                    }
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
                            return Some((
                                Ok(SseEvent {
                                    response_status: Some(status),
                                    transport_retries: Some(retry_count),
                                    request_id: request_id.as_ref().clone(),
                                    ..SseEvent::default()
                                }),
                                None,
                            ));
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
    let status = response.head.status;
    let retry_count = response.head.retry_count;
    let provider_request_id = Arc::new(response.head.request_id.clone());
    Box::pin(futures_util::stream::unfold(
        Some((
            response.body,
            JsonDecoder::new(),
            VecDeque::<Result<SseEvent>>::new(),
            false,
            provider_request_id,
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
                    if !attached {
                        event.response_status = Some(status);
                        event.transport_retries = Some(retry_count);
                        event.request_id.clone_from(request_id.as_ref());
                        attached = true;
                    }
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
                            return Some((
                                Ok(SseEvent {
                                    response_status: Some(status),
                                    transport_retries: Some(retry_count),
                                    request_id: request_id.as_ref().clone(),
                                    ..SseEvent::default()
                                }),
                                None,
                            ));
                        }
                        return None;
                    }
                }
            }
        },
    ))
}
