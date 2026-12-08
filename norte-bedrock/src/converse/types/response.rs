//! Reading a `ConverseStream` frame: its headers, its event, and its errors.
//!
//! Two levels, kept apart. The framing gives one message of headers and a
//! payload; the header `:message-type` says whether that payload is an event,
//! an exception or a protocol error, and `:event-type` says which event. A
//! response that opened with `200` can still carry a failure this way, so a
//! frame that is not an event ends the stream as a typed error, with the code
//! and the message AWS sent.

use norte_core::{Error, ProviderError, ProviderErrorKind, Result};
use norte_http::eventstream::EventStreamMessage;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::events::{Event, MessageStart};

/// The event name of a frame's payload, or the error the frame reports.
///
/// # Errors
///
/// Returns a provider error for an exception or protocol-error frame, and a
/// decode error for an event this wire does not know or a payload that does
/// not fit it.
pub(crate) fn event(message: &EventStreamMessage) -> Result<Event> {
    let message_type = message.header(":message-type").unwrap_or("event");
    match message_type {
        "event" => known_event(message),
        "exception" | "error" => Err(failure(message)),
        other => Err(decode_error(&format!("unknown :message-type `{other}`"))),
    }
}

/// The payload of one known event, decoded as the shape its name promises.
fn known_event(message: &EventStreamMessage) -> Result<Event> {
    let name = message
        .header(":event-type")
        .ok_or_else(|| decode_error("an event frame without :event-type"))?;
    let event = match name {
        "messageStart" => {
            // Validated like every other payload, then dropped: the wire's
            // role is always the model's.
            let start: MessageStart = read(message)?;
            let _role = start.role();
            Event::MessageStart
        }
        "contentBlockStart" => Event::ContentBlockStart(read(message)?),
        "contentBlockDelta" => Event::ContentBlockDelta(read(message)?),
        "contentBlockStop" => Event::ContentBlockStop(read(message)?),
        "messageStop" => Event::MessageStop(read(message)?),
        "metadata" => Event::Metadata(read(message)?),
        other => return Err(decode_error(&format!("unknown :event-type `{other}`"))),
    };
    Ok(event)
}

/// The payload as one shape, whatever the event name promised.
fn read<T: DeserializeOwned>(message: &EventStreamMessage) -> Result<T> {
    serde_json::from_slice(&message.payload).map_err(|error| decode_error(&error.to_string()))
}

/// The typed error a frame's exception describes.
fn failure(message: &EventStreamMessage) -> Error {
    let payload: Value = serde_json::from_slice(&message.payload).unwrap_or(Value::Null);
    let text = |field: &str| payload.get(field).and_then(Value::as_str);
    let code = message
        .header(":exception-type")
        .or_else(|| message.header(":error-code"))
        .map(ToOwned::to_owned)
        .or_else(|| text("code").map(ToOwned::to_owned));
    let detail = message
        .header(":error-message")
        .map(ToOwned::to_owned)
        .or_else(|| text("message").map(ToOwned::to_owned))
        .unwrap_or_else(|| "the provider reported a failure".to_owned());
    let kind = match code.as_deref().unwrap_or_default() {
        "throttlingException" | "ThrottlingException" => ProviderErrorKind::RateLimited,
        "serviceQuotaExceededException" => ProviderErrorKind::QuotaExceeded,
        "accessDeniedException" | "AccessDeniedException" => ProviderErrorKind::Permission,
        "validationException" | "ValidationException" => ProviderErrorKind::InvalidRequest,
        "resourceNotFoundException" | "ResourceNotFoundException" => ProviderErrorKind::NotFound,
        "modelStreamErrorException" | "internalServerException" | "InternalServerException" => {
            ProviderErrorKind::ServerError
        }
        "modelTimeoutException" => ProviderErrorKind::Transport,
        "modelNotReadyException" => ProviderErrorKind::ModelOverloaded,
        _ => ProviderErrorKind::Other,
    };
    let mut provider = ProviderError::new(kind, detail);
    if let Some(code) = code {
        provider = provider.with_code(code);
    }
    if !payload.is_null() {
        provider = provider.with_extension("payload", payload);
    }
    Error::provider(provider)
}

/// A decode error of this wire, named as one.
pub(crate) fn decode_error(reason: &str) -> Error {
    Error::provider(ProviderError::new(
        ProviderErrorKind::Decode,
        format!("bedrock converse stream: {reason}"),
    ))
}
