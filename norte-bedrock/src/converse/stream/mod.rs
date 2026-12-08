//! The `ConverseStream` decoder: one stateful machine over content blocks.
//!
//! `Bedrock` indexes its blocks, so the decoder keeps one state per index
//! instead of inventing ranges: a text block, a reasoning block and a tool call
//! are told apart by what their deltas carry, and a block that closes is
//! finished exactly once.
//!
//! Completion is the wire's, not the transport's: `messageStop` says why the
//! model stopped, `metadata` (usage and metrics) follows it, and the stream is
//! only over after both. An end of input before `messageStop` is a truncation,
//! not a stop.

mod events;
mod machine;
mod metadata;

pub use events::{EventStreamEvent, WireStream};

use norte_core::ModelStream;
use norte_http::{Ending, Quirks, decode_model_stream};

use crate::continuity::BedrockContinuity;

use machine::Decoder;

/// Maps the framed `ConverseStream` response into core stream events.
pub(crate) fn map(
    stream: WireStream,
    continuity: BedrockContinuity,
    quirks: &Quirks,
) -> ModelStream {
    let mut decoder = Decoder::new(continuity, quirks);
    decode_model_stream(
        stream,
        Ending::from_termination(quirks.iter().find_map(|quirk| match quirk {
            norte_http::Quirk::StreamTermination(termination) => Some(*termination),
            _ => None,
        })),
        move |event| decoder.decode(&event.message),
    )
}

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
            decoder: Decoder::new(continuity, &norte_http::Quirks::new()),
        }
    }

    /// Decodes one event, named as the framing's `:event-type` header names it.
    ///
    /// # Errors
    ///
    /// Returns a codec error for malformed input.
    pub fn decode(
        &mut self,
        event_type: &str,
        payload: &str,
    ) -> norte_core::Result<Vec<norte_core::StreamEvent>> {
        let message = norte_http::eventstream::EventStreamMessage {
            headers: std::collections::BTreeMap::from([
                (
                    ":message-type".to_owned(),
                    norte_http::eventstream::HeaderValue::String("event".to_owned()),
                ),
                (
                    ":event-type".to_owned(),
                    norte_http::eventstream::HeaderValue::String(event_type.to_owned()),
                ),
            ]),
            payload: bytes::Bytes::copy_from_slice(payload.as_bytes()),
        };
        self.decoder.decode(&message)
    }
}
