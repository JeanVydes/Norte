//! Native music composition and sound design, independent of speech synthesis.
use crate::{MediaPart, ModelRef, Result, Usage};
use std::time::Duration;

/// Whether the sound effect ends or is conditioned to loop smoothly.
#[derive(Clone, Copy)]
pub enum SoundEnding {
    /// A standalone sound.
    OneShot,
    /// Ask the model to produce a seamless loop.
    Loop,
}

/// A general sound-effect prompt.
pub struct SoundRequest {
    /// Provider and model.
    pub model: ModelRef,
    /// Description of the effect.
    pub description: String,
    /// Requested length; omission leaves the choice to the model.
    pub duration: Option<Duration>,
    /// Loop conditioning.
    pub ending: SoundEnding,
}

impl SoundRequest {
    /// Creates a one-shot sound request with provider-selected duration.
    #[must_use]
    pub fn new(model: ModelRef, description: impl Into<String>) -> Self {
        Self {
            model,
            description: description.into(),
            duration: None,
            ending: SoundEnding::OneShot,
        }
    }

    /// Requests a duration without converting it to provider-specific units.
    #[must_use]
    pub fn with_duration(mut self, duration: Duration) -> Self {
        self.duration = Some(duration);
        self
    }

    /// Selects one-shot or loop conditioning.
    #[must_use]
    pub fn with_ending(mut self, ending: SoundEnding) -> Self {
        self.ending = ending;
        self
    }
}

/// Vocal conditioning, not an assertion about the result.
#[derive(Clone, Copy)]
pub enum VocalMode {
    /// Let the model choose.
    Automatic,
    /// Ask for instrumental music only.
    Instrumental,
}

/// A native music composition request, distinct from a sound effect.
pub struct MusicRequest {
    /// Provider and model.
    pub model: ModelRef,
    /// Description of the composition.
    pub prompt: String,
    /// Requested duration.
    pub duration: Option<Duration>,
    /// Vocal conditioning.
    pub vocals: VocalMode,
}

impl MusicRequest {
    /// Creates a music request with provider-selected duration and vocals.
    #[must_use]
    pub fn new(model: ModelRef, prompt: impl Into<String>) -> Self {
        Self {
            model,
            prompt: prompt.into(),
            duration: None,
            vocals: VocalMode::Automatic,
        }
    }

    /// Requests a duration without converting it to provider-specific units.
    #[must_use]
    pub fn with_duration(mut self, duration: Duration) -> Self {
        self.duration = Some(duration);
        self
    }

    /// Sets vocal conditioning without asserting anything about the result.
    #[must_use]
    pub fn with_vocals(mut self, vocals: VocalMode) -> Self {
        self.vocals = vocals;
        self
    }
}

/// Generated audio and any provider-reported accounting.
pub struct GeneratedAudio {
    /// Encoded audio artifact.
    pub audio: MediaPart,
    /// Billing or usage only when reported.
    pub usage: Option<Usage>,
}

/// Produces general sounds, without synthesizing speech or composing music.
#[async_trait::async_trait]
pub trait SoundGenerator: Send + Sync {
    /// Generate the sound effect.
    ///
    /// # Errors
    /// Returns validation, protocol or transport errors.
    async fn generate_sound(&self, input: SoundRequest) -> Result<GeneratedAudio>;
}

/// Composes music with a model trained for music generation.
#[async_trait::async_trait]
pub trait MusicGenerator: Send + Sync {
    /// Compose a music artifact.
    ///
    /// # Errors
    /// Returns validation, protocol or transport errors.
    async fn compose(&self, input: MusicRequest) -> Result<GeneratedAudio>;
}
