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

use norte_core::{ModelStream, StreamLimits};
use norte_http::{Ending, Quirks, decode_model_stream};

use crate::continuity::BedrockContinuity;

use machine::Decoder;

pub use machine::Limits;

/// Maps the framed `ConverseStream` response into core stream events, keeping
/// the decoder's own state within the request's stream limits.
pub(crate) fn map(
    stream: WireStream,
    continuity: BedrockContinuity,
    quirks: &Quirks,
    limits: &StreamLimits,
) -> ModelStream {
    let mut decoder = Decoder::with_limits(
        continuity,
        quirks,
        Limits::from_stream(
            limits,
            &norte_http::eventstream::EventStreamLimits::default(),
        ),
    );
    decode_model_stream(
        stream,
        Ending::from_termination(quirks.iter().find_map(|quirk| match quirk {
            norte_http::Quirk::StreamTermination(termination) => Some(*termination),
            _ => None,
        })),
        move |event| decoder.decode(&event.message),
    )
}

#[cfg(feature = "fuzz")]
mod fuzz;
#[cfg(feature = "fuzz")]
pub use fuzz::FuzzConverse;
