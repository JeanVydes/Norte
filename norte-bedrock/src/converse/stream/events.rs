//! The framing side of a `ConverseStream`: an AWS `EventStream` response as a
//! stream of events the shared pipeline can read.
//!
//! The transport gives the head and the bytes; this decodes the bytes with
//! [`EventStreamDecoder`] and attaches the head's metadata to the first event,
//! exactly as the `SSE` path does. Nothing here knows what a Bedrock event
//! means: the payload stays opaque, and the `Converse` decoder is what reads it.

use std::collections::VecDeque;

use futures_util::StreamExt;
use norte_core::Result;
use norte_http::eventstream::{EventStreamDecoder, EventStreamLimits, EventStreamMessage};
use norte_http::{HttpResponse, WireEvent};

/// One event of a `ConverseStream` response, as the shared pipeline reads it.
///
/// The framing gives the headers and the payload; this carries both, so the
/// wire decoder sees the `:event-type` the payload's shape depends on.
#[derive(Clone, Debug)]
pub struct EventStreamEvent {
    /// The decoded frame: its headers and its payload.
    pub message: EventStreamMessage,
    response_status: Option<u16>,
    transport_retries: Option<u32>,
    request_id: Option<String>,
}

/// A stream of framed events, as the wire decoder consumes it.
pub type WireStream =
    std::pin::Pin<Box<dyn futures_core::Stream<Item = Result<EventStreamEvent>> + Send + 'static>>;

impl WireEvent for EventStreamEvent {
    fn is_empty(&self) -> bool {
        self.message.payload.is_empty()
    }

    fn response_status(&self) -> Option<u16> {
        self.response_status
    }

    fn transport_retries(&self) -> Option<u32> {
        self.transport_retries
    }

    fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }
}

impl EventStreamEvent {
    /// Turns an opened response into the framed events the decoder reads.
    ///
    /// The status, the retry count and the request id of the head are attached
    /// to the first event, so a consumer sees them even when the body carries
    /// no event of its own.
    #[must_use = "a stream is only read when it is polled"]
    pub fn stream_of(response: HttpResponse) -> WireStream {
        Self::stream_with(response, EventStreamLimits::default())
    }

    /// The same, under explicit framing limits.
    #[must_use = "a stream is only read when it is polled"]
    pub fn stream_with(response: HttpResponse, limits: EventStreamLimits) -> WireStream {
        let status = response.head.status;
        let retries = response.head.retry_count;
        let request_id = response.head.request_id.clone();
        Box::pin(futures_util::stream::unfold(
            Some((
                response.body,
                EventStreamDecoder::new(limits),
                VecDeque::<Result<EventStreamMessage>>::new(),
                false,
            )),
            move |state| {
                let request_id = request_id.clone();
                async move {
                    let (mut body, mut decoder, mut pending, mut attached) = state?;
                    loop {
                        if let Some(message) = pending.pop_front() {
                            let message = match message {
                                Ok(message) => message,
                                Err(error) => return Some((Err(error), None)),
                            };
                            let event = EventStreamEvent {
                                message,
                                response_status: (!attached).then_some(status),
                                transport_retries: (!attached).then_some(retries),
                                request_id: (!attached).then(|| request_id.clone()).flatten(),
                            };
                            attached = true;
                            return Some((Ok(event), Some((body, decoder, pending, attached))));
                        }
                        match body.next().await {
                            Some(Ok(bytes)) => pending.extend(decoder.push(&bytes)),
                            Some(Err(error)) => return Some((Err(error), None)),
                            None => {
                                if let Err(error) = decoder.finish() {
                                    return Some((Err(error), None));
                                }
                                if !attached {
                                    return Some((
                                        Ok(EventStreamEvent {
                                            message: EventStreamMessage {
                                                headers: std::collections::BTreeMap::new(),
                                                payload: bytes::Bytes::new(),
                                            },
                                            response_status: Some(status),
                                            transport_retries: Some(retries),
                                            request_id: request_id.clone(),
                                        }),
                                        None,
                                    ));
                                }
                                return None;
                            }
                        }
                    }
                }
            },
        ))
    }
}
