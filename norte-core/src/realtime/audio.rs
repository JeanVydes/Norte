//! The neutral media description reported for a realtime audio chunk.
use crate::MimeType;
use std::num::NonZeroU32;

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
