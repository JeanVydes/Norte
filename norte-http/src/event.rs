//! One decoded event of a wire stream, whatever framing carried it.
//!
//! `SSE`, newline-delimited `JSON` and the AWS `EventStream` all deliver a
//! sequence of documents with optional metadata attached by the transport. A
//! wire decoder needs only the document and that metadata, so the pipeline from
//! framed events to neutral events is written once over this trait instead of
//! once per framing.

use crate::SseEvent;

/// One event of a framed stream.
///
/// It is the input of [`decode_model_stream`](crate::decode_model_stream): the
/// framing decides how a document is found, and the wire decides what it means.
pub trait WireEvent: Send {
    /// The event's document, which the wire's decoder maps to neutral events.
    fn payload(&self) -> &str;

    /// The `HTTP` status of the response, attached by the transport.
    fn response_status(&self) -> Option<u16>;

    /// Connection retries performed before the response arrived.
    fn transport_retries(&self) -> Option<u32>;

    /// The provider's id for the request, when it sent one.
    fn request_id(&self) -> Option<&str>;
}

impl WireEvent for SseEvent {
    fn payload(&self) -> &str {
        &self.data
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
