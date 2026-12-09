//! Streamed audio output of the `Chat Completions` wire.
//!
//! The vendor sends the audio as base64 chunks plus a transcript and an id, and
//! the id is what lets an assistant turn be replayed by reference. The bytes
//! become media chunks as they arrive; the id and the transcript are settled
//! into the part metadata when the block closes.

use norte_core::wire::{base64_decode, opt_str};
use norte_core::{MediaKind, MediaMetadata, MimeType, Result, StreamEvent};
use serde_json::Value;

use super::super::AUDIO_ID_KEY;

/// The part index of the single audio stream: the audio events carry no index
/// of their own, so it is a constant well clear of the text and tool indices.
pub(super) const AUDIO_INDEX: u32 = 3;
/// Chat Completions streams output audio as raw 16-bit little-endian PCM.
const AUDIO_MIME: &str = "audio/pcm16";

/// The audio of one stream, accumulated across chunks.
#[derive(Clone, Debug, Default)]
pub(super) struct AudioStream {
    started: bool,
    id: Option<String>,
    transcript: String,
}

impl AudioStream {
    /// Reads one `audio` delta, emitting the media events it completes.
    ///
    /// # Errors
    ///
    /// Returns a codec error when the MIME type or the base64 payload is not
    /// valid.
    pub(super) fn read(&mut self, audio: &Value, events: &mut Vec<StreamEvent>) -> Result<()> {
        if self.id.is_none() {
            self.id = opt_str(audio, "id").map(ToOwned::to_owned);
        }
        if let Some(text) = opt_str(audio, "transcript").filter(|text| !text.is_empty()) {
            self.transcript.push_str(text);
        }
        if let Some(data) = opt_str(audio, "data").filter(|data| !data.is_empty()) {
            let bytes = base64_decode("openai", data)?;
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
        }
        Ok(())
    }

    /// Closes the block, if one was open: the metadata first, then the empty
    /// final chunk.
    pub(super) fn flush(&mut self) -> Vec<StreamEvent> {
        if !self.started {
            return Vec::new();
        }
        self.started = false;
        let mut metadata = MediaMetadata::default();
        if let Some(id) = self.id.take() {
            metadata
                .extension
                .insert(AUDIO_ID_KEY.to_owned(), Value::String(id));
        }
        let transcript = std::mem::take(&mut self.transcript);
        if !transcript.is_empty() {
            metadata.transcript = Some(transcript);
        }
        vec![
            StreamEvent::MediaMetadata {
                index: AUDIO_INDEX,
                metadata,
            },
            StreamEvent::MediaChunk {
                index: AUDIO_INDEX,
                bytes: Vec::new(),
                last: true,
            },
        ]
    }
}
