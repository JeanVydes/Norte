//! Speech recognition and synthesis, independent of music and sound effects.
use crate::{MediaPart, ModelRef, Result, domain::usage::Usage};

/// A transcription request in the audio's original language.
pub struct TranscriptionRequest {
    /// Provider and model.
    pub model: ModelRef,
    /// Speech-bearing audio.
    pub audio: MediaPart,
    /// Preserve the source language or translate using a native audio endpoint.
    pub task: RecognitionTask,
    /// Vocabulary or textual context hint.
    pub prompt: Option<String>,
}

/// Requested timestamp information; omitted timing is never estimated.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum TranscriptTiming {
    /// Plain text without timings.
    #[default]
    None,
    /// Word-level timings.
    Words,
    /// Segment-level timings.
    Segments,
    /// Request both levels.
    WordsAndSegments,
}

/// Native recognition and translation have different request contracts.
pub enum RecognitionTask {
    /// Recognize in the spoken language, optionally supplying a source language hint.
    Transcribe {
        /// Native source language code.
        language: Option<String>,
        /// Return the requested granularity.
        timing: TranscriptTiming,
    },
    /// Native audio-to-English translation, without unsupported timestamp granularities.
    TranslateToEnglish,
}

/// Provider-reported text and offsets from the start of the recording.
pub struct TimedText {
    /// Recognized word or segment.
    pub text: String,
    /// Inclusive start offset.
    pub start: std::time::Duration,
    /// End offset, not before the start.
    pub end: std::time::Duration,
}

/// Text and accounting reported by speech recognition.
pub struct Transcript {
    /// Recognized text; may be empty for silence.
    pub text: String,
    /// Detected language if returned.
    pub language: Option<String>,
    /// Word timings when requested and reported.
    pub words: Option<Vec<TimedText>>,
    /// Segment timings when requested and reported.
    pub segments: Option<Vec<TimedText>>,
    /// Provider-reported accounting only.
    pub usage: Option<Usage>,
}

/// Encoded audio requested from a speech synthesizer.
#[derive(Clone, Copy)]
pub enum SpeechEncoding {
    /// MPEG layer III.
    Mp3,
    /// Linear PCM in a RIFF container.
    Wav,
    /// FLAC lossless stream.
    Flac,
}

/// Text and voice controls for a speech synthesis call.
pub struct SpeechRequest {
    /// Provider and model.
    pub model: ModelRef,
    /// Text to speak.
    pub text: String,
    /// Native voice identifier; no global voice catalog.
    pub voice: String,
    /// Output encoding.
    pub format: SpeechEncoding,
    /// Optional style direction.
    pub instructions: Option<String>,
}

/// Native, non-streaming speech recognition.
#[async_trait::async_trait]
pub trait SpeechRecognizer: Send + Sync {
    /// Transcribe the supplied audio, without translating it.
    ///
    /// # Errors
    /// Returns validation, capability, transport or wire errors.
    async fn transcribe(&self, input: TranscriptionRequest) -> Result<Transcript>;
}

/// Native speech synthesis.
#[async_trait::async_trait]
pub trait SpeechSynthesizer: Send + Sync {
    /// Synthesize a bounded, complete audio artifact.
    ///
    /// # Errors
    /// Returns validation, capability, transport or wire errors.
    async fn synthesize(&self, input: SpeechRequest) -> Result<MediaPart>;
}

/// Native byte streaming for encoded speech. Dropping the body abandons the transfer.
#[async_trait::async_trait]
pub trait SpeechStream: Send + Sync {
    /// Open the raw audio byte stream, limiting aggregate bytes even without a Content-Length.
    ///
    /// # Errors
    /// Returns validation and protocol errors; a limit or transport error may also occur in the stream.
    async fn stream_speech(
        &self,
        input: SpeechRequest,
        max_bytes: std::num::NonZeroUsize,
    ) -> Result<crate::FileDownload>;
}
