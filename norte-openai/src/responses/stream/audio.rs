//! Streamed audio output of the `Responses` wire.
//!
//! The events carry no index, so the single audio stream is pinned to a fixed
//! part index well clear of the item indices. The bytes become media chunks as
//! they arrive; the transcript is settled into the part metadata when the block
//! closes.

use norte_core::wire::{base64_decode, str_field};
use norte_core::{MediaKind, MediaMetadata, MimeType, Result, StreamEvent};
use serde_json::Value;

/// The part index of the single audio stream.
pub(super) const AUDIO_INDEX: u32 = 10_000;
/// The Responses wire streams raw 16-bit little-endian PCM at 24 kHz.
const AUDIO_MIME: &str = "audio/pcm16";

/// The audio of one stream, accumulated across events.
#[derive(Clone, Debug, Default)]
pub(super) struct AudioStream {
    started: bool,
    transcript: String,
}

impl AudioStream {
    /// Reads one `response.audio.delta`.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the payload is not valid base64 or the MIME
    /// type is invalid.
    pub(super) fn delta(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        let bytes = base64_decode("openai", str_field("openai", value, "delta")?)?;
        let mut events = Vec::new();
        if !self.started {
            self.started = true;
            events.push(StreamEvent::MediaStart {
                index: AUDIO_INDEX,
                kind: MediaKind::Audio,
                mime: MimeType::new(AUDIO_MIME)?,
                metadata: MediaMetadata::default(),
            });
        }
        events.push(StreamEvent::MediaChunk {
            index: AUDIO_INDEX,
            bytes,
            last: false,
        });
        Ok(events)
    }

    /// Closes the block, if one was open: the transcript first, then the empty
    /// final chunk.
    pub(super) fn done(&mut self) -> Vec<StreamEvent> {
        if !self.started {
            return Vec::new();
        }
        self.started = false;
        let mut events = Vec::new();
        if !self.transcript.is_empty() {
            let mut metadata = MediaMetadata::default();
            metadata.transcript = Some(std::mem::take(&mut self.transcript));
            events.push(StreamEvent::MediaMetadata {
                index: AUDIO_INDEX,
                metadata,
            });
        }
        events.push(StreamEvent::MediaChunk {
            index: AUDIO_INDEX,
            bytes: Vec::new(),
            last: true,
        });
        events
    }

    /// Reads one `response.audio.transcript.delta`, which produces no event of
    /// its own: the transcript travels with the audio it describes.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the event carries no delta.
    pub(super) fn transcript(&mut self, value: &Value) -> Result<Vec<StreamEvent>> {
        self.transcript
            .push_str(str_field("openai", value, "delta")?);
        Ok(Vec::new())
    }
}
