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

impl TranscriptionRequest {
    /// Requests transcription in the source language with no timestamps.
    #[must_use]
    pub fn new(model: ModelRef, audio: MediaPart) -> Self {
        Self {
            model,
            audio,
            task: RecognitionTask::Transcribe {
                language: None,
                timing: TranscriptTiming::None,
            },
            prompt: None,
        }
    }

    /// Sets the native recognition or translation task.
    #[must_use]
    pub fn with_task(mut self, task: RecognitionTask) -> Self {
        self.task = task;
        self
    }

    /// Adds vocabulary or textual context for recognition.
    #[must_use]
    pub fn with_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.prompt = Some(prompt.into());
        self
    }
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

impl RecognitionTask {
    /// Recognizes speech in its original language without requesting timestamps.
    #[must_use]
    pub fn transcribe() -> Self {
        Self::Transcribe {
            language: None,
            timing: TranscriptTiming::None,
        }
    }

    /// Transcribes with a source language and requested timestamp granularity.
    #[must_use]
    pub fn transcribe_with_language(language: impl Into<String>, timing: TranscriptTiming) -> Self {
        Self::Transcribe {
            language: Some(language.into()),
            timing,
        }
    }

    /// Transcribes without a source-language hint, requesting the supplied timing granularity.
    #[must_use]
    pub fn transcribe_with_timing(timing: TranscriptTiming) -> Self {
        Self::Transcribe {
            language: None,
            timing,
        }
    }

    /// Uses the native audio-to-English translation operation.
    #[must_use]
    pub fn translate_to_english() -> Self {
        Self::TranslateToEnglish
    }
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

impl SpeechRequest {
    /// Creates a synthesis request with the required provider voice and encoding.
    #[must_use]
    pub fn new(
        model: ModelRef,
        text: impl Into<String>,
        voice: impl Into<String>,
        format: SpeechEncoding,
    ) -> Self {
        Self {
            model,
            text: text.into(),
            voice: voice.into(),
            format,
            instructions: None,
        }
    }

    /// Adds provider-native style instructions.
    #[must_use]
    pub fn with_instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }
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
