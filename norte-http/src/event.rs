//! One decoded event of a wire stream, whatever framing carried it.
//!
//! `SSE`, newline-delimited `JSON` and the AWS `EventStream` all deliver a
//! sequence of events with optional metadata attached by the transport. A wire
//! decoder needs only the event and that metadata, so the pipeline from framed
//! events to neutral events is written once over this trait instead of once per
//! framing.

use crate::SseEvent;

/// One event of a framed stream.
///
/// It is the input of [`decode_model_stream`](crate::decode_model_stream): the
/// framing decides how an event is found, and the wire decides what it means.
pub trait WireEvent: Send {
    /// Whether the event carries no document at all, which is what a transport
    /// metadata event is: the status and the request id, and nothing to decode.
    fn is_empty(&self) -> bool;

    /// The `HTTP` status of the response, attached by the transport.
    fn response_status(&self) -> Option<u16>;

    /// Connection retries performed before the response arrived.
    fn transport_retries(&self) -> Option<u32>;

    /// The provider's id for the request, when it sent one.
    fn request_id(&self) -> Option<&str>;
}

impl WireEvent for SseEvent {
    fn is_empty(&self) -> bool {
        self.data.is_empty()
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
