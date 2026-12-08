//! The entry point the `fuzz` crate drives with arbitrary payloads.
//!
//! It exists only with the `fuzz` feature, and is not part of the supported
//! API: it wraps the decoder so a fuzz target can feed one payload at a time
//! without building a transport.

use norte_core::{Result, StreamEvent, StreamLimits};
use norte_http::Quirks;
use norte_http::eventstream::{EventStreamLimits, EventStreamMessage, HeaderValue};

use super::machine::{Decoder, Limits as NorteLimits};
use crate::continuity::BedrockContinuity;

/// A stateful entry point the `fuzz` crate drives with arbitrary payloads.
///
/// Enabled by the `fuzz` feature. It is not part of the supported API.
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub struct FuzzConverse {
    decoder: Decoder,
}

#[cfg(feature = "fuzz")]
impl FuzzConverse {
    /// Creates a decoder bound to `continuity`.
    #[must_use]
    pub fn new(continuity: BedrockContinuity) -> Self {
        Self {
            decoder: Decoder::with_limits(
                continuity,
                &Quirks::new(),
                NorteLimits::from_stream(&StreamLimits::default(), &EventStreamLimits::default()),
            ),
        }
    }

    /// Decodes one event, named as the framing's `:event-type` header names it.
    ///
    /// # Errors
    ///
    /// Returns a codec error for malformed input.
    pub fn decode(&mut self, event_type: &str, payload: &str) -> Result<Vec<StreamEvent>> {
        let headers = std::collections::BTreeMap::from([
            (
                ":message-type".to_owned(),
                HeaderValue::String("event".to_owned()),
            ),
            (
                ":event-type".to_owned(),
                HeaderValue::String(event_type.to_owned()),
            ),
        ]);
        self.decoder.decode(&EventStreamMessage {
            headers,
            payload: bytes::Bytes::copy_from_slice(payload.as_bytes()),
        })
    }
}
