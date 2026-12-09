//! Optional descriptions of individual audio events, without copying the audio.
use super::{RealtimeEvent, RealtimeFrame};
use crate::MimeType;
use std::{collections::BTreeMap, num::NonZeroU32};

/// What the wire actually reported for one audio chunk. No session defaults
/// or parameters from outgoing microphone audio are inferred.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RealtimeAudioFormat {
    mime: MimeType,
    sample_rate_hz: Option<NonZeroU32>,
}
impl RealtimeAudioFormat {
    /// Describe a reported audio MIME type, optionally with a known sample rate.
    /// Returns none for a non-audio MIME type.
    #[must_use]
    pub fn new(mime: MimeType, sample_rate_hz: Option<NonZeroU32>) -> Option<Self> {
        let (kind, _) = mime.as_str().split_once('/')?;
        kind.eq_ignore_ascii_case("audio").then_some(Self {
            mime,
            sample_rate_hz,
        })
    }
    /// Media type without parameters.
    #[must_use]
    pub fn mime(&self) -> &MimeType {
        &self.mime
    }
    /// Sample rate in Hz when explicitly known.
    #[must_use]
    pub fn sample_rate_hz(&self) -> Option<NonZeroU32> {
        self.sample_rate_hz
    }
}

/// The original frame plus optional wire-reported metadata keyed to its ordered
/// events. Bytes live only in the original [`RealtimeEvent::Audio`] payload.
#[derive(Default)]
pub struct DetailedRealtimeFrame {
    frame: RealtimeFrame,
    audio: BTreeMap<usize, RealtimeAudioFormat>,
}
impl From<RealtimeFrame> for DetailedRealtimeFrame {
    fn from(frame: RealtimeFrame) -> Self {
        Self {
            frame,
            audio: BTreeMap::new(),
        }
    }
}
impl DetailedRealtimeFrame {
    /// Borrow the original frame, including its native correlation.
    #[must_use]
    pub fn frame(&self) -> &RealtimeFrame {
        &self.frame
    }
    /// Move out the original frame without copying event payloads.
    #[must_use]
    pub fn into_frame(self) -> RealtimeFrame {
        self.frame
    }
    /// The format for the event at this index, if the wire reported one.
    #[must_use]
    pub fn audio_format(&self, event_index: usize) -> Option<&RealtimeAudioFormat> {
        self.audio.get(&event_index)
    }
    /// Append an event with no additional format information.
    pub fn push(&mut self, event: RealtimeEvent) {
        self.frame.events.push(event);
    }
    /// Append audio and its format atomically at the same event index.
    pub fn push_audio(&mut self, audio: Vec<u8>, format: RealtimeAudioFormat) {
        self.audio.insert(self.frame.events.len(), format);
        self.push(RealtimeEvent::Audio(audio));
    }
}
